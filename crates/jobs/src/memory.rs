#[cfg(target_os = "linux")]
mod linux;

pub(crate) fn available_memory_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        linux::available_memory_bytes()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}
