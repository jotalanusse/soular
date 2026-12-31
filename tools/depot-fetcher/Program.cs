using System.Collections.Concurrent;
using System.Security.Cryptography;
using System.Text.Json;
using SteamKit2;
using SteamKit2.Authentication;
using SteamKit2.CDN;

var options = Options.Parse(args);
if (options is null)
{
    Console.Error.WriteLine("usage: depot-fetcher login|list|download --username <name> [--manifests <file>] [--job <file>] [--seed-job <file>] [--out <dir>] [--parallel <chunks>] [--depot <id>]");
    return 2;
}

try
{
    await using var session = await Session.Open(options.Username, options.Command == "login", options.DepotId);
    switch (options.Command)
    {
        case "login":
            Console.WriteLine("logged in; the login token is saved for later runs");
            return 0;
        case "list":
            return await List(session, options);
        case "download":
            return await Download(session, options);
        default:
            Console.Error.WriteLine($"unknown command {options.Command}");
            return 2;
    }
}
catch (FetcherException error)
{
    Console.Error.WriteLine($"error: {error.Message}");
    return 1;
}

static async Task<int> List(Session session, Options options)
{
    var ids = File.ReadAllLines(Required(options.Manifests, "--manifests"))
        .Select(line => line.Trim())
        .Where(line => line.Length > 0)
        .Select(ulong.Parse)
        .Distinct()
        .ToList();
    var output = Directory.CreateDirectory(Required(options.Output, "--out")).FullName;
    var done = 0;
    await Parallel.ForEachAsync(ids, new ParallelOptions { MaxDegreeOfParallelism = 4 }, async (id, _) =>
    {
        try
        {
            var manifest = await session.Manifest(id);
            var files = manifest.Files!
                .Where(file => file.Flags.HasFlag(EDepotFileFlag.Directory) == false)
                .Select(file => new ListedFile(
                    file.FileName.Replace('\\', '/'),
                    file.TotalSize,
                    Convert.ToHexString(file.FileHash).ToLowerInvariant()))
                .ToList();
            var text = JsonSerializer.Serialize(new Listing(id.ToString(), files), Json.Options);
            await File.WriteAllTextAsync(Path.Combine(output, $"{id}.json"), text);
            Console.WriteLine($"listed {id} ({files.Count} files) [{Interlocked.Increment(ref done)}/{ids.Count}]");
        }
        catch (Exception error) when (error is not OutOfMemoryException)
        {
            await File.WriteAllTextAsync(Path.Combine(output, $"{id}.error"), error.Message);
            Console.WriteLine($"refused {id}: {error.Message} [{Interlocked.Increment(ref done)}/{ids.Count}]");
        }
    });
    return 0;
}

static async Task<int> Download(Session session, Options options)
{
    var jobs = ReadJobs(Required(options.Job, "--job"));
    var output = Directory.CreateDirectory(Required(options.Output, "--out")).FullName;
    var seeds = options.SeedJob is null
        ? new Dictionary<string, LocalChunk>()
        : await ReadLocalChunks(session, ReadJobs(options.SeedJob), output);
    var chunkSlots = new SemaphoreSlim(options.Parallel);
    var done = 0;
    long bytes = 0;
    await Parallel.ForEachAsync(jobs, new ParallelOptions { MaxDegreeOfParallelism = 4 }, async (job, _) =>
    {
        var target = Path.Combine(output, job.Sha1);
        if (File.Exists(target))
        {
            Console.WriteLine($"present {job.Sha1} {job.Path} [{Interlocked.Increment(ref done)}/{jobs.Count}]");
            return;
        }
        try
        {
            var file = await FindFile(session, job);
            var partial = target + ".partial";
            await using (var stream = new FileStream(partial, FileMode.Create, FileAccess.ReadWrite, FileShare.None))
            {
                stream.SetLength((long)file.TotalSize);
                var writeLock = new SemaphoreSlim(1);
                await Task.WhenAll(file.Chunks.Select(async chunk =>
                {
                    await chunkSlots.WaitAsync();
                    try
                    {
                        byte[] data;
                        if (seeds.Count != 0 &&
                            chunk.ChunkID is { } chunkId &&
                            seeds.TryGetValue(Convert.ToHexString(chunkId), out var seed) &&
                            seed.Size == chunk.UncompressedLength)
                        {
                            data = await seed.Read();
                        }
                        else
                        {
                            data = await session.Chunk(chunk);
                            Interlocked.Add(ref bytes, chunk.CompressedLength);
                        }
                        await writeLock.WaitAsync();
                        try
                        {
                            stream.Position = (long)chunk.Offset;
                            await stream.WriteAsync(data);
                        }
                        finally
                        {
                            writeLock.Release();
                        }
                    }
                    finally
                    {
                        chunkSlots.Release();
                    }
                }));
                await stream.FlushAsync();
                stream.Position = 0;
                var sha1 = Convert.ToHexString(await SHA1.HashDataAsync(stream)).ToLowerInvariant();
                if (sha1 != job.Sha1)
                {
                    throw new FetcherException($"{job.Path} of manifest {job.ManifestId} has SHA-1 {sha1}, expected {job.Sha1}");
                }
            }
            File.Move(partial, target);
            Console.WriteLine($"downloaded {job.Sha1} {job.Path} ({file.TotalSize} bytes) [{Interlocked.Increment(ref done)}/{jobs.Count}, {Interlocked.Read(ref bytes) / 1_000_000} MB transferred]");
        }
        catch (Exception error) when (error is not OutOfMemoryException)
        {
            File.Delete(target + ".partial");
            await File.WriteAllTextAsync(target + ".error", error.Message);
            Console.WriteLine($"failed {job.Sha1} {job.Path}: {error.Message} [{Interlocked.Increment(ref done)}/{jobs.Count}]");
        }
    });
    return 0;
}

static List<Job> ReadJobs(string path) => File.ReadAllLines(path)
    .Select(line => line.Split(' ', StringSplitOptions.RemoveEmptyEntries))
    .Where(parts => parts.Length == 3)
    .Select(parts => new Job(ulong.Parse(parts[0]), parts[1], parts[2].ToLowerInvariant()))
    .Where(job => job.Sha1.Length == 40 && job.Sha1.All(Uri.IsHexDigit))
    .DistinctBy(job => job.Sha1)
    .ToList();

static async Task<DepotManifest.FileData> FindFile(Session session, Job job)
{
    var manifest = await session.Manifest(job.ManifestId);
    var file = manifest.Files!.FirstOrDefault(file => file.FileName.Replace('\\', '/') == job.Path)
        ?? throw new FetcherException($"manifest {job.ManifestId} has no {job.Path}");
    if (!Convert.ToHexString(file.FileHash).Equals(job.Sha1, StringComparison.OrdinalIgnoreCase))
    {
        throw new FetcherException($"{job.Path} of manifest {job.ManifestId} has an unexpected SHA-1");
    }
    return file;
}

static async Task<Dictionary<string, LocalChunk>> ReadLocalChunks(
    Session session, List<Job> jobs, string directory)
{
    var chunks = new ConcurrentDictionary<string, LocalChunk>();
    await Parallel.ForEachAsync(jobs, new ParallelOptions { MaxDegreeOfParallelism = 4 }, async (job, _) =>
    {
        var path = Path.Combine(directory, job.Sha1);
        if (!File.Exists(path))
        {
            return;
        }
        try
        {
            var file = await FindFile(session, job);
            await using var stream = File.OpenRead(path);
            if ((ulong)stream.Length != file.TotalSize ||
                !job.Sha1.Equals(Convert.ToHexString(await SHA1.HashDataAsync(stream)), StringComparison.OrdinalIgnoreCase))
            {
                return;
            }
            foreach (var chunk in file.Chunks)
            {
                if (chunk.ChunkID is { } chunkId)
                {
                    chunks.TryAdd(Convert.ToHexString(chunkId),
                        new LocalChunk(path, checked((long)chunk.Offset), chunk.UncompressedLength));
                }
            }
        }
        catch (Exception error) when (error is not OutOfMemoryException)
        {
            Console.WriteLine($"could not reuse {job.Sha1} {job.Path}: {error.Message}");
        }
    });
    Console.WriteLine($"indexed {chunks.Count} verified local chunks");
    return new Dictionary<string, LocalChunk>(chunks);
}

static string Required(string? value, string name) =>
    value ?? throw new FetcherException($"{name} is required");

sealed class Session : IAsyncDisposable
{
    const int Attempts = 4;
    static readonly string StateDirectory = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "..", "state"));

    readonly SteamClient client = new();
    readonly CallbackManager callbacks;
    readonly CancellationTokenSource stop = new();
    readonly Task loop;
    readonly ConcurrentDictionary<ulong, Task<DepotManifest>> manifests = new();
    Client cdn = null!;
    byte[] depotKey = [];
    List<Server> servers = [];
    int nextServer;
    readonly uint depotId;

    Session(uint depotId)
    {
        this.depotId = depotId;
        callbacks = new CallbackManager(client);
        loop = Task.Run(() =>
        {
            while (!stop.IsCancellationRequested)
            {
                callbacks.RunWaitCallbacks(TimeSpan.FromMilliseconds(100));
            }
        });
    }

    public static async Task<Session> Open(string username, bool mayAskForPassword, uint depotId)
    {
        var session = new Session(depotId);
        await session.Connect();
        await session.LogOn(username, mayAskForPassword);
        await session.PrepareDownloads();
        return session;
    }

    async Task Connect()
    {
        var connected = new TaskCompletionSource();
        using var onConnected = callbacks.Subscribe<SteamClient.ConnectedCallback>(_ => connected.TrySetResult());
        using var onDisconnected = callbacks.Subscribe<SteamClient.DisconnectedCallback>(_ =>
            connected.TrySetException(new FetcherException("could not connect to Steam")));
        client.Connect();
        await connected.Task;
    }

    async Task LogOn(string username, bool mayAskForPassword)
    {
        Directory.CreateDirectory(StateDirectory);
        var tokenPath = Path.Combine(StateDirectory, $"{username}.token");
        string token;
        if (File.Exists(tokenPath))
        {
            token = (await File.ReadAllTextAsync(tokenPath)).Trim();
        }
        else if (mayAskForPassword)
        {
            Console.Write($"Steam password for {username}: ");
            var password = ReadHidden();
            var auth = await client.Authentication.BeginAuthSessionViaCredentialsAsync(new AuthSessionDetails
            {
                Username = username,
                Password = password,
                IsPersistentSession = true,
                Authenticator = new UserConsoleAuthenticator(),
            });
            var result = await auth.PollingWaitForResultAsync();
            token = result.RefreshToken;
            await File.WriteAllTextAsync(tokenPath, token);
            if (!OperatingSystem.IsWindows())
                File.SetUnixFileMode(tokenPath, UnixFileMode.UserRead | UnixFileMode.UserWrite);
        }
        else
        {
            throw new FetcherException($"no saved login for {username}; run `depot-fetcher login --username {username}` first");
        }

        var loggedOn = new TaskCompletionSource<EResult>();
        using var onLoggedOn = callbacks.Subscribe<SteamUser.LoggedOnCallback>(callback => loggedOn.TrySetResult(callback.Result));
        client.GetHandler<SteamUser>()!.LogOn(new SteamUser.LogOnDetails
        {
            Username = username,
            AccessToken = token,
            ShouldRememberPassword = true,
            LoginID = 0x534F554C,
        });
        var logOnResult = await loggedOn.Task;
        if (logOnResult != EResult.OK)
        {
            throw new FetcherException($"Steam refused the login: {logOnResult}");
        }
        Console.WriteLine("logged in to Steam");
    }

    async Task PrepareDownloads()
    {
        var key = await client.GetHandler<SteamApps>()!.GetDepotDecryptionKey(depotId, Steam.AppId);
        if (key.Result != EResult.OK)
        {
            throw new FetcherException($"no depot key for {depotId}: {key.Result}");
        }
        depotKey = key.DepotKey;
        var all = await client.GetHandler<SteamContent>()!.GetServersForSteamPipe();
        servers = all
            .Where(server => server.Type is "SteamCache" or "CDN")
            .OrderBy(server => server.WeightedLoad)
            .ToList();
        if (servers.Count == 0)
        {
            throw new FetcherException("Steam named no content server");
        }
        cdn = new Client(client);
    }

    public Task<DepotManifest> Manifest(ulong id) => manifests.GetOrAdd(id, FetchManifest);

    async Task<DepotManifest> FetchManifest(ulong id)
    {
        var code = await client.GetHandler<SteamContent>()!.GetManifestRequestCode(depotId, Steam.AppId, id, "public");
        if (code == 0)
        {
            throw new FetcherException("no manifest request code (Steam no longer serves this manifest)");
        }
        var manifest = await WithRetries(server => cdn.DownloadManifestAsync(depotId, id, code, server, depotKey));
        if (manifest.ManifestGID != id || manifest.DepotID != depotId)
        {
            throw new FetcherException($"unexpected identity for manifest {id} of depot {depotId}");
        }
        if (manifest.FilenamesEncrypted)
        {
            manifest.DecryptFilenames(depotKey);
        }
        return manifest;
    }

    public async Task<byte[]> Chunk(DepotManifest.ChunkData chunk)
    {
        return await WithRetries(async server =>
        {
            var buffer = new byte[chunk.UncompressedLength];
            var written = await cdn.DownloadDepotChunkAsync(depotId, chunk, server, buffer, depotKey);
            if (written != chunk.UncompressedLength)
            {
                throw new FetcherException($"chunk returned {written} of {chunk.UncompressedLength} bytes");
            }
            return buffer;
        });
    }

    async Task<T> WithRetries<T>(Func<Server, Task<T>> action)
    {
        Exception? last = null;
        for (var attempt = 0; attempt < Attempts; attempt++)
        {
            var server = servers[(int)((uint)Interlocked.Increment(ref nextServer) % servers.Count)];
            try
            {
                return await action(server);
            }
            catch (Exception error) when (error is not FetcherException && error is not OutOfMemoryException)
            {
                last = error;
                await Task.Delay(TimeSpan.FromSeconds(1 << attempt));
            }
        }
        throw new FetcherException($"failed after {Attempts} attempts: {last?.Message}");
    }

    static string ReadHidden()
    {
        var text = new System.Text.StringBuilder();
        while (true)
        {
            var key = Console.ReadKey(intercept: true);
            if (key.Key == ConsoleKey.Enter)
            {
                Console.WriteLine();
                return text.ToString();
            }
            if (key.Key == ConsoleKey.Backspace)
            {
                if (text.Length > 0)
                {
                    text.Length--;
                }
                continue;
            }
            text.Append(key.KeyChar);
        }
    }

    public async ValueTask DisposeAsync()
    {
        client.GetHandler<SteamUser>()?.LogOff();
        client.Disconnect();
        stop.Cancel();
        await loop;
    }
}

static class Steam
{
    public const uint AppId = 1422450;
    public const uint PresentationDepotId = 1422451;
    public const uint LibraryDepotId = 1422452;
    public const uint ContentDepotId = 1422456;
}

sealed class FetcherException(string message) : Exception(message);

sealed record Options(string Command, string Username, string? Manifests, string? Job, string? SeedJob, string? Output, int Parallel, uint DepotId)
{
    public static Options? Parse(string[] args)
    {
        if (args.Length % 2 == 0 || args[0] is not ("login" or "list" or "download"))
        {
            return null;
        }
        var values = new Dictionary<string, string>();
        for (var index = 1; index < args.Length; index += 2)
        {
            values[args[index]] = args[index + 1];
        }
        if (!values.TryGetValue("--username", out var username))
        {
            return null;
        }
        var parallel = 16;
        if (values.TryGetValue("--parallel", out var text) &&
            (!int.TryParse(text, out parallel) || parallel <= 0))
        {
            return null;
        }
        var depotId = Steam.LibraryDepotId;
        if (values.TryGetValue("--depot", out var requestedDepot) &&
            (!uint.TryParse(requestedDepot, out depotId) ||
             (depotId is not (Steam.LibraryDepotId or Steam.ContentDepotId or Steam.PresentationDepotId))))
        {
            return null;
        }
        return new Options(args[0], username, values.GetValueOrDefault("--manifests"), values.GetValueOrDefault("--job"), values.GetValueOrDefault("--seed-job"), values.GetValueOrDefault("--out"), parallel, depotId);
    }
}

sealed record ListedFile(string Path, ulong Size, string Sha1);

sealed record Listing(string ManifestId, List<ListedFile> Files);

sealed record Job(ulong ManifestId, string Path, string Sha1);

sealed record LocalChunk(string Path, long Offset, uint Size)
{
    public async Task<byte[]> Read()
    {
        await using var source = File.OpenRead(Path);
        source.Position = Offset;
        var bytes = new byte[Size];
        await source.ReadExactlyAsync(bytes);
        return bytes;
    }
}

static class Json
{
    public static readonly JsonSerializerOptions Options = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        WriteIndented = true,
    };
}
