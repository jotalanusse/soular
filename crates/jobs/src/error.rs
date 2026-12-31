#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JobsError {
    #[error(
        "job count {value:?} is neither a positive number of threads nor a negative number of threads to leave free"
    )]
    InvalidJobCount { value: String },
    #[error(
        "memory limit {value:?} is neither a positive size in bytes with an optional K, M, G or T suffix nor a percentage from 1% to 100%"
    )]
    InvalidMemoryLimit { value: String },
    #[error("{name} is not Unicode")]
    InvalidVariable { name: &'static str },
    #[error(
        "a memory limit of {percent}% needs the available memory, which this platform does not report"
    )]
    MissingAvailableMemory { percent: u8 },
}
