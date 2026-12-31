use std::fmt;
use std::num::NonZeroUsize;
use std::process::Command;
use std::str::FromStr;

use crate::JobsError;
use crate::memory::available_memory_bytes;

/// The environment variable holding the job count; a `--jobs` flag wins over it.
pub const JOBS_VARIABLE: &str = "SOULAR_JOBS";
/// The environment variable holding the memory limit; a `--memory-limit` flag wins over it.
pub const MEMORY_LIMIT_VARIABLE: &str = "SOULAR_MEMORY_LIMIT";

const BINARY_SUFFIXES: [(char, u32); 4] = [('K', 10), ('M', 20), ('G', 30), ('T', 40)];
const BYTES_PER_MEBIBYTE: u64 = 1 << 20;

/// A job count as written: a number of threads, or a number of threads to leave free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobCount {
    Exactly(NonZeroUsize),
    AllBut(NonZeroUsize),
}

impl JobCount {
    /// The number of threads to use; leaving more free than there are still uses one.
    pub fn resolve(self, available_parallelism: NonZeroUsize) -> NonZeroUsize {
        match self {
            Self::Exactly(job_count) => job_count,
            Self::AllBut(free_count) => {
                NonZeroUsize::new(available_parallelism.get().saturating_sub(free_count.get()))
                    .unwrap_or(NonZeroUsize::MIN)
            }
        }
    }
}

impl FromStr for JobCount {
    type Err = JobsError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || JobsError::InvalidJobCount {
            value: text.to_owned(),
        };
        let (number, variant): (&str, fn(NonZeroUsize) -> Self) = match text.strip_prefix('-') {
            Some(number) => (number, Self::AllBut),
            None => (text, Self::Exactly),
        };
        digits(number)
            .and_then(|number| number.parse().ok())
            .map(variant)
            .ok_or_else(invalid)
    }
}

/// A memory limit as written: a size, or a share of the memory available at the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryLimit {
    Bytes(u64),
    /// From 1 to 100.
    PercentOfAvailable(u8),
}

impl MemoryLimit {
    /// The limit in bytes. A percentage needs the available memory.
    pub fn resolve(self, available_memory_bytes: Option<u64>) -> Result<u64, JobsError> {
        match self {
            Self::Bytes(size_bytes) => Ok(size_bytes),
            Self::PercentOfAvailable(percent) => available_memory_bytes
                .map(|available| {
                    let percent = u64::from(percent);
                    available / 100 * percent + available % 100 * percent / 100
                })
                .ok_or(JobsError::MissingAvailableMemory { percent }),
        }
    }
}

impl FromStr for MemoryLimit {
    type Err = JobsError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || JobsError::InvalidMemoryLimit {
            value: text.to_owned(),
        };
        if let Some(percent) = text.strip_suffix('%') {
            return digits(percent)
                .and_then(|percent| percent.parse().ok())
                .filter(|percent| (1..=100).contains(percent))
                .map(Self::PercentOfAvailable)
                .ok_or_else(invalid);
        }
        let (size, shift) = BINARY_SUFFIXES
            .iter()
            .find_map(|(suffix, shift)| Some((text.strip_suffix(*suffix)?, *shift)))
            .unwrap_or((text, 0));
        digits(size)
            .and_then(|size| size.parse::<u64>().ok())
            .filter(|size| *size > 0)
            .and_then(|size| size.checked_mul(1 << shift))
            .map(Self::Bytes)
            .ok_or_else(invalid)
    }
}

/// The limits one command works within, resolved once when it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceLimits {
    /// The number of threads doing work at once.
    pub job_count: NonZeroUsize,
    /// The memory the tasks running at once may be estimated to use; `None` when no
    /// limit was given and the platform does not report available memory.
    pub memory_limit_bytes: Option<u64>,
}

impl ResourceLimits {
    /// Resolves the limits: a flag wins over its environment variable, which wins over
    /// the default of every available thread and all memory available now.
    pub fn resolve(
        job_count: Option<JobCount>,
        memory_limit: Option<MemoryLimit>,
    ) -> Result<Self, JobsError> {
        let job_count = match job_count {
            Some(job_count) => Some(job_count),
            None => variable(JOBS_VARIABLE)?,
        };
        let memory_limit = match memory_limit {
            Some(memory_limit) => Some(memory_limit),
            None => variable(MEMORY_LIMIT_VARIABLE)?,
        };
        let available_parallelism =
            std::thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
        Self::resolve_with(
            job_count,
            memory_limit,
            available_parallelism,
            available_memory_bytes(),
        )
    }

    /// The limits a parent command handed down in the environment, or the defaults.
    pub fn from_environment() -> Result<Self, JobsError> {
        Self::resolve(None, None)
    }

    /// Hands the limits down to a child as numbers, so that it does not measure the
    /// memory its siblings already use.
    pub fn export_to(&self, command: &mut Command) {
        command.env(JOBS_VARIABLE, self.job_count.to_string());
        match self.memory_limit_bytes {
            Some(memory_limit_bytes) => {
                command.env(MEMORY_LIMIT_VARIABLE, memory_limit_bytes.to_string());
            }
            None => {
                command.env_remove(MEMORY_LIMIT_VARIABLE);
            }
        }
    }

    /// How many tasks of one kind may run at once where the executor takes only a
    /// count: the memory limit divided by the task's estimate, between one and the
    /// job count.
    pub fn task_count(&self, estimate_bytes: u64) -> NonZeroUsize {
        let Some(memory_limit_bytes) = self.memory_limit_bytes else {
            return self.job_count;
        };
        let fitting_count = memory_limit_bytes / estimate_bytes.max(1);
        usize::try_from(fitting_count)
            .ok()
            .and_then(NonZeroUsize::new)
            .map_or(NonZeroUsize::MIN, |fitting_count| {
                fitting_count.min(self.job_count)
            })
    }

    fn resolve_with(
        job_count: Option<JobCount>,
        memory_limit: Option<MemoryLimit>,
        available_parallelism: NonZeroUsize,
        available_memory_bytes: Option<u64>,
    ) -> Result<Self, JobsError> {
        Ok(Self {
            job_count: job_count.map_or(available_parallelism, |job_count| {
                job_count.resolve(available_parallelism)
            }),
            memory_limit_bytes: match memory_limit {
                Some(memory_limit) => Some(memory_limit.resolve(available_memory_bytes)?),
                None => available_memory_bytes,
            },
        })
    }
}

impl fmt::Display for ResourceLimits {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "jobs {}, ", self.job_count)?;
        match self.memory_limit_bytes {
            Some(memory_limit_bytes) => write!(
                formatter,
                "memory limit {} MiB",
                memory_limit_bytes / BYTES_PER_MEBIBYTE
            ),
            None => formatter.write_str("no memory limit"),
        }
    }
}

fn digits(text: &str) -> Option<&str> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())).then_some(text)
}

fn variable<Value: FromStr<Err = JobsError>>(
    name: &'static str,
) -> Result<Option<Value>, JobsError> {
    match std::env::var(name) {
        Ok(text) => text.parse().map(Some),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(JobsError::InvalidVariable { name }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn threads(count: usize) -> NonZeroUsize {
        NonZeroUsize::new(count).unwrap_or(NonZeroUsize::MIN)
    }

    #[test]
    fn a_job_count_is_a_number_of_threads_or_a_number_to_leave_free() {
        assert_eq!("4".parse(), Ok(JobCount::Exactly(threads(4))));
        assert_eq!("-2".parse(), Ok(JobCount::AllBut(threads(2))));
        assert_eq!(
            JobCount::Exactly(threads(4)).resolve(threads(12)),
            threads(4)
        );
        assert_eq!(
            JobCount::Exactly(threads(64)).resolve(threads(12)),
            threads(64)
        );
        assert_eq!(
            JobCount::AllBut(threads(2)).resolve(threads(12)),
            threads(10)
        );
    }

    #[test]
    fn leaving_every_thread_free_still_uses_one() {
        assert_eq!(
            JobCount::AllBut(threads(12)).resolve(threads(12)),
            threads(1)
        );
        assert_eq!(
            JobCount::AllBut(threads(99)).resolve(threads(12)),
            threads(1)
        );
    }

    #[test]
    fn zero_signs_spaces_and_words_are_not_job_counts() {
        for text in ["0", "-0", "", "-", "+4", " 4", "4 ", "four", "1.5", "--2"] {
            assert_eq!(
                text.parse::<JobCount>(),
                Err(JobsError::InvalidJobCount {
                    value: text.to_owned()
                }),
                "job count {text:?}"
            );
        }
    }

    #[test]
    fn a_memory_limit_is_bytes_with_a_binary_suffix_or_a_percentage() {
        assert_eq!("1048576".parse(), Ok(MemoryLimit::Bytes(1 << 20)));
        assert_eq!("512K".parse(), Ok(MemoryLimit::Bytes(512 << 10)));
        assert_eq!("512M".parse(), Ok(MemoryLimit::Bytes(512 << 20)));
        assert_eq!("8G".parse(), Ok(MemoryLimit::Bytes(8 << 30)));
        assert_eq!("2T".parse(), Ok(MemoryLimit::Bytes(2 << 40)));
        assert_eq!("50%".parse(), Ok(MemoryLimit::PercentOfAvailable(50)));
        assert_eq!("100%".parse(), Ok(MemoryLimit::PercentOfAvailable(100)));
    }

    #[test]
    fn zero_overflow_unknown_suffixes_and_bad_percentages_are_not_memory_limits() {
        for text in [
            "0",
            "0G",
            "",
            "G",
            "%",
            "0%",
            "101%",
            "8g",
            "8GB",
            "8 G",
            "-8G",
            "1.5G",
            "18446744073709551616",
            "17179869184T",
        ] {
            assert_eq!(
                text.parse::<MemoryLimit>(),
                Err(JobsError::InvalidMemoryLimit {
                    value: text.to_owned()
                }),
                "memory limit {text:?}"
            );
        }
    }

    #[test]
    fn the_defaults_are_every_thread_and_all_available_memory() -> Result<(), JobsError> {
        let limits = ResourceLimits::resolve_with(None, None, threads(12), Some(20 << 30))?;
        assert_eq!(
            limits,
            ResourceLimits {
                job_count: threads(12),
                memory_limit_bytes: Some(20 << 30),
            }
        );
        Ok(())
    }

    #[test]
    fn a_percentage_is_taken_of_the_available_memory() -> Result<(), JobsError> {
        let limits = ResourceLimits::resolve_with(
            Some(JobCount::AllBut(threads(4))),
            Some(MemoryLimit::PercentOfAvailable(50)),
            threads(12),
            Some(20 << 30),
        )?;
        assert_eq!(limits.job_count, threads(8));
        assert_eq!(limits.memory_limit_bytes, Some(10 << 30));
        Ok(())
    }

    #[test]
    fn without_a_memory_reading_a_size_holds_a_percentage_fails_and_the_default_is_no_limit()
    -> Result<(), JobsError> {
        let sized = ResourceLimits::resolve_with(
            None,
            Some(MemoryLimit::Bytes(8 << 30)),
            threads(4),
            None,
        )?;
        assert_eq!(sized.memory_limit_bytes, Some(8 << 30));
        assert_eq!(
            ResourceLimits::resolve_with(
                None,
                Some(MemoryLimit::PercentOfAvailable(50)),
                threads(4),
                None
            ),
            Err(JobsError::MissingAvailableMemory { percent: 50 })
        );
        let unlimited = ResourceLimits::resolve_with(None, None, threads(4), None)?;
        assert_eq!(unlimited.memory_limit_bytes, None);
        Ok(())
    }

    #[test]
    fn a_child_receives_both_limits_as_numbers() {
        let mut command = Command::new("child");
        ResourceLimits {
            job_count: threads(3),
            memory_limit_bytes: Some(8 << 30),
        }
        .export_to(&mut command);
        let variables: Vec<_> = command
            .get_envs()
            .map(|(name, value)| (name.to_owned(), value.map(ToOwned::to_owned)))
            .collect();
        assert_eq!(
            variables,
            [
                (JOBS_VARIABLE.into(), Some("3".into())),
                (MEMORY_LIMIT_VARIABLE.into(), Some("8589934592".into())),
            ]
        );
    }

    #[test]
    fn a_task_count_is_the_memory_limit_over_the_estimate_between_one_and_the_job_count() {
        let limits = ResourceLimits {
            job_count: threads(12),
            memory_limit_bytes: Some(18 << 30),
        };
        assert_eq!(limits.task_count(5 << 30), threads(3));
        assert_eq!(limits.task_count(1 << 30), threads(12));
        assert_eq!(limits.task_count(40 << 30), threads(1));
        assert_eq!(limits.task_count(0), threads(12));
        let unlimited = ResourceLimits {
            job_count: threads(12),
            memory_limit_bytes: None,
        };
        assert_eq!(unlimited.task_count(40 << 30), threads(12));
    }

    #[test]
    fn the_limits_print_as_one_line() {
        let limits = ResourceLimits {
            job_count: threads(12),
            memory_limit_bytes: Some(19 << 30),
        };
        assert_eq!(limits.to_string(), "jobs 12, memory limit 19456 MiB");
    }
}
