using System.Security.Cryptography;
using System.Text.Json;
using ValveKeyValue;
using ValvePak;
using ValveResourceFormat;
using ValveResourceFormat.ResourceTypes;

if (args.Length < 2)
{
    Console.Error.WriteLine("usage: GameplayOracle <VPK directory> <member path>...");
    return 2;
}

using var package = new Package();
package.Read(args[0]);
using var writer = new Utf8JsonWriter(Console.OpenStandardOutput());
writer.WriteStartObject();
foreach (var path in args.Skip(1))
{
    var entry = package.FindEntry(path) ?? throw new InvalidDataException($"Missing {path}");
    package.ReadEntry(entry, out var bytes, validateCrc: true);
    using var resource = new Resource { FileName = path };
    resource.Read(new MemoryStream(bytes));
    var block = (BinaryKV3)resource.DataBlock!;
    writer.WriteStartObject(path);
    writer.WriteString("sha256", Convert.ToHexStringLower(SHA256.HashData(bytes)));
    writer.WritePropertyName("value");
    WriteValue(writer, block.Data.Root, includeFlag: true);
    writer.WriteEndObject();
}
writer.WriteEndObject();
return 0;

static void WriteValue(Utf8JsonWriter writer, KVObject node, bool includeFlag)
{
    writer.WriteStartObject();
    if (includeFlag && node.Flag != KVFlag.None)
    {
        writer.WriteString("type", "tagged");
        writer.WriteStartObject("value");
        writer.WriteNumber("flag", (byte)node.Flag);
        writer.WritePropertyName("value");
        WriteValue(writer, node, includeFlag: false);
        writer.WriteEndObject();
        writer.WriteEndObject();
        return;
    }
    var type = node.ValueType;
    writer.WriteString("type", type switch
    {
        KVValueType.Collection => "object",
        KVValueType.Array => "array",
        KVValueType.Null => "null",
        KVValueType.Boolean => "boolean",
        KVValueType.Int16 => "int16",
        KVValueType.UInt16 => "uint16",
        KVValueType.Int32 => "int32",
        KVValueType.UInt32 => "uint32",
        KVValueType.Int64 => "int64",
        KVValueType.UInt64 => "uint64",
        KVValueType.FloatingPoint => "float32",
        KVValueType.FloatingPoint64 => "float64",
        KVValueType.String => "string",
        _ => throw new InvalidDataException($"Unsupported KV3 value {type}"),
    });
    switch (type)
    {
        case KVValueType.Collection:
            writer.WriteStartObject("value");
            foreach (var child in node.Children)
            {
                writer.WritePropertyName(child.Key);
                WriteValue(writer, child.Value, includeFlag: true);
            }
            writer.WriteEndObject();
            break;
        case KVValueType.Array:
            writer.WriteStartArray("value");
            foreach (var child in node.Children)
            {
                WriteValue(writer, child.Value, includeFlag: true);
            }
            writer.WriteEndArray();
            break;
        case KVValueType.Null: break;
        case KVValueType.Boolean: writer.WriteBoolean("value", (bool)node); break;
        case KVValueType.Int16: writer.WriteNumber("value", (short)node); break;
        case KVValueType.UInt16: writer.WriteNumber("value", (ushort)node); break;
        case KVValueType.Int32: writer.WriteNumber("value", (int)node); break;
        case KVValueType.UInt32: writer.WriteNumber("value", (uint)node); break;
        case KVValueType.Int64: writer.WriteNumber("value", (long)node); break;
        case KVValueType.UInt64: writer.WriteNumber("value", (ulong)node); break;
        case KVValueType.FloatingPoint: writer.WriteNumber("value", BitConverter.SingleToUInt32Bits((float)node)); break;
        case KVValueType.FloatingPoint64: writer.WriteNumber("value", BitConverter.DoubleToUInt64Bits((double)node)); break;
        case KVValueType.String: writer.WriteString("value", (string)node); break;
    }
    writer.WriteEndObject();
}
