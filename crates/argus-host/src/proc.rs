//! The host's only constructor of child processes. The runner starts each process for
//! a Run that core recorded first; git and the PTY wrapper start theirs here too, so a
//! review of "what does argus execute" starts from one place.

use std::ffi::OsStr;
use std::process::Command;

#[expect(
    clippy::disallowed_methods,
    reason = "this is the host's one process constructor"
)]
pub(crate) fn command(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}

/// Starts the child in its own process group where the OS has them, so a stop reaches
/// what it started too. Windows stops the tree with `taskkill /T` instead.
pub(crate) fn isolate(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        let _ = command;
    }
}

/// The terminating signal of `status`, where the OS reports one. Windows has exit
/// codes only, so an abnormal end is reported as `None`.
pub(crate) fn terminating_signal(status: &std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal()
    }
    #[cfg(windows)]
    {
        let _ = status;
        None
    }
}
