#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;
#[cfg(feature = "frame-bench")]
use std::time::{Duration, Instant};

use gpui_kit::{App, Asset, Global, ImageCacheItem, RenderImage, Resource, Window};

use super::resize;

const MAX_SOURCES: usize = 512;
const MAX_BYTES: usize = 128 * 1024 * 1024;
const SIZES_PER_SOURCE: usize = 3;

#[derive(Default, Debug)]
pub(crate) struct CacheStats {
    pub(crate) bytes: usize,
    pub(crate) images: usize,
    pub(crate) pending: usize,
    pub(crate) hits: u64,
    pub(crate) requests: u64,
    #[cfg(feature = "frame-bench")]
    pub(crate) work: Duration,
}

impl CacheStats {
    pub(crate) fn read(cx: &mut App) -> Self {
        let Some(cache) = cx.try_global::<Cache>() else {
            return Self::default();
        };
        let mut pending = Vec::new();
        for (&path, source) in &cache.sources {
            for variant in &source.variants {
                if variant.image.is_none() {
                    pending.push(Request {
                        path,
                        edge: variant.edge,
                    });
                }
            }
        }
        for key in pending {
            if let Some(Some(result)) = cx.fetch_asset::<Prepared>(&key) {
                store(key, result, cx);
            }
        }
        trim(cx);
        let Some(cache) = cx.try_global::<Cache>() else {
            return Self::default();
        };
        let mut stats = Self {
            bytes: cache.bytes,
            hits: cache.hits,
            requests: cache.requests,
            #[cfg(feature = "frame-bench")]
            work: cache.work,
            ..Self::default()
        };
        for source in cache.sources.values() {
            stats.pending += usize::from(source.original.get().is_none());
            for variant in &source.variants {
                if variant.image.is_some() {
                    stats.images += 1;
                } else {
                    stats.pending += 1;
                }
            }
        }
        stats
    }
}

#[derive(Clone, Copy, Hash)]
struct Request {
    path: &'static str,
    edge: u32,
}

#[derive(Clone)]
struct Prepared {
    image: Arc<RenderImage>,
    #[cfg(feature = "frame-bench")]
    elapsed: Duration,
}

impl Asset for Prepared {
    type Source = Request;
    type Output = Option<Self>;

    fn load(key: Request, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let original = cx
            .try_global::<Cache>()
            .and_then(|cache| cache.sources.get(key.path))
            .and_then(|source| source.original.get());
        async move {
            #[cfg(feature = "frame-bench")]
            let start = Instant::now();
            let image = resize::prepare(original?.ok()?.as_ref(), key.edge)?;
            Some(Self {
                image,
                #[cfg(feature = "frame-bench")]
                elapsed: start.elapsed(),
            })
        }
    }
}

struct Variant {
    edge: u32,
    image: Option<Arc<RenderImage>>,
}

impl Variant {
    fn release(self, path: &'static str, cx: &mut App) {
        cx.remove_asset::<Prepared>(&Request {
            path,
            edge: self.edge,
        });
        if let Some(image) = self.image {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
    }
}

struct Source {
    original: ImageCacheItem,
    variants: Vec<Variant>,
    last_use: u64,
    bytes: usize,
}

impl Source {
    fn release(self, path: &'static str, cx: &mut App) {
        for variant in self.variants {
            variant.release(path, cx);
        }
        if let Some(Ok(original)) = self.original.get() {
            cx.defer(move |cx| cx.drop_image(original, None));
        }
    }
}

#[derive(Default)]
struct Cache {
    sources: HashMap<&'static str, Source>,
    bytes: usize,
    clock: u64,
    hits: u64,
    requests: u64,
    #[cfg(feature = "frame-bench")]
    work: Duration,
}

impl Global for Cache {}

pub(super) fn icon(
    path: &'static str,
    edge: u32,
    window: &mut Window,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let cache = cx.default_global::<Cache>();
    if let Some(source) = cache.sources.get_mut(path)
        && let Some(last) = source.variants.last()
        && last.edge == edge
        && let Some(image) = &last.image
    {
        cache.clock += 1;
        source.last_use = cache.clock;
        cache.hits += 1;
        return Some(image.clone());
    }
    original(path, window, cx)?;
    prepared(path, edge, window, cx)
}

pub(super) fn original(
    path: &'static str,
    window: &Window,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let cache = cx.default_global::<Cache>();
    if !cache.sources.contains_key(path) {
        let original = ImageCacheItem::new(&Resource::Embedded(path.into()), cx);
        cx.default_global::<Cache>().sources.insert(
            path,
            Source {
                original,
                variants: Vec::new(),
                last_use: 0,
                bytes: 0,
            },
        );
    }
    let cache = cx.default_global::<Cache>();
    cache.clock += 1;
    let entry = cache.sources.get_mut(path)?;
    entry.last_use = cache.clock;
    let image = entry.original.use_image(window);
    if let Some(Ok(image)) = &image
        && entry.bytes == 0
    {
        entry.bytes = bytes(image);
        cache.bytes += entry.bytes;
    }
    if cache.bytes > MAX_BYTES || cache.sources.len() > MAX_SOURCES {
        trim(cx);
    }
    image?.inspect_err(|_| super::failure::DECODE.report()).ok()
}

pub(super) fn prepared(
    path: &'static str,
    edge: u32,
    window: &mut Window,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    let resize = crate::window_resize::Phase::read(window.window_handle(), cx);
    let cache = cx.default_global::<Cache>();
    let source = cache.sources.get_mut(path)?;
    let sizes = &mut source.variants;
    let mut retired = None;
    if let Some(index) = sizes.iter().position(|v| v.edge == edge) {
        sizes[index..].rotate_left(1);
        if let Some(image) = &sizes.last()?.image {
            cache.hits += 1;
            return Some(image.clone());
        }
    } else {
        if resize == crate::window_resize::Phase::Active
            && let Some(image) = nearest(sizes, edge)
        {
            cache.hits += 1;
            return Some(image);
        }
        cache.requests += 1;
        if sizes.len() == SIZES_PER_SOURCE {
            let stale = sizes.iter().position(|v| v.image.is_none()).unwrap_or(0);
            let old = sizes.remove(stale);
            let released = old.image.as_deref().map_or(0, bytes);
            source.bytes -= released;
            cache.bytes -= released;
            retired = Some(old);
        }
        sizes.push(Variant { edge, image: None });
    }
    if let Some(old) = retired {
        old.release(path, cx);
    }
    let key = Request { path, edge };
    if let Some(result) = window.use_asset::<Prepared>(&key, cx) {
        if let Some(result) = result {
            let image = result.image.clone();
            store(key, result, cx);
            trim(cx);
            return Some(image);
        }
        return cx.global::<Cache>().sources.get(path)?.original.get()?.ok();
    }
    nearest(&cx.global::<Cache>().sources.get(path)?.variants, edge)
}

fn nearest(sizes: &[Variant], edge: u32) -> Option<Arc<RenderImage>> {
    sizes
        .iter()
        .filter(|variant| variant.image.is_some())
        .min_by_key(|variant| variant.edge.abs_diff(edge))
        .and_then(|variant| variant.image.clone())
}

fn bytes(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

fn trim(cx: &mut App) {
    loop {
        let cache = cx.default_global::<Cache>();
        if cache.sources.len() <= MAX_SOURCES && cache.bytes <= MAX_BYTES {
            break;
        }
        let Some((&path, _)) = cache.sources.iter().min_by_key(|(_, entry)| entry.last_use) else {
            break;
        };
        let Some(entry) = cache.sources.remove(path) else {
            break;
        };
        cache.bytes -= entry.bytes;
        entry.release(path, cx);
    }
}

fn store(key: Request, result: Prepared, cx: &mut App) {
    let cache = cx.default_global::<Cache>();
    let Some(source) = cache.sources.get_mut(key.path) else {
        return;
    };
    let Some(variant) = source.variants.iter_mut().find(|v| v.edge == key.edge) else {
        return;
    };
    let size = bytes(&result.image);
    #[cfg(feature = "frame-bench")]
    {
        cache.work += result.elapsed;
    }
    cache.bytes += size;
    source.bytes += size;
    variant.image = Some(result.image);
}
