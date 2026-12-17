use std::process::{ExitStatus, Output};

use thiserror::Error;

#[derive(derive_more::Debug)]
#[debug("{inner:?}")]
pub struct CmdOutput {
    inner: Output,
}
impl CmdOutput {
    pub fn is_success(&self) -> bool {
        self.inner.status.success()
    }

    pub fn status(&self) -> i32 {
        self.inner.status.code().unwrap_or(-1)
    }

    pub fn stdout_raw(&self) -> &[u8] {
        &self.inner.stdout
    }

    pub fn stdout(&self) -> Result<String, CmdOutputErr> {
        Self::decode_string(self.inner.stdout.clone())
    }

    pub fn stderr_raw(&self) -> &[u8] {
        &self.inner.stderr
    }

    pub fn stderr(&self) -> Result<String, CmdOutputErr> {
        Self::decode_string(self.inner.stderr.clone())
    }

    fn decode_string(bytes: Vec<u8>) -> Result<String, CmdOutputErr> {
        let string = String::from_utf8(bytes)?;

        Ok(string)
    }
}

impl From<Output> for CmdOutput {
    fn from(output: Output) -> Self {
        Self { inner: output }
    }
}

#[derive(Debug, Error)]
pub enum CmdError {
    #[error(transparent)]
    Run(std::io::Error),
    #[error(
        "Command {command} failed with status {status:?} and output {output:?}",
        command = .0.command,
        status = .0.output.status(),
        output = .0.output.stderr(),
    )]
    Failed(FailedCommand),
    #[error(
        "Command {command} failed with status {status:?}",
        command = .0.command,
        status = .0.status
    )]
    FailedStatus(FailedCommandStatus),
    #[error(transparent)]
    Decode(#[from] CmdOutputErr),
    #[error("Command timed out")]
    Timeout,
    #[error("Imagemagick returned an error: {0}")]
    Imagemagick(String),
    #[error("Imagemagick finished but the output file {0:?} does not exist")]
    ImagemagickNoOutput(std::path::PathBuf),
}

#[derive(Debug)]
pub struct FailedCommand {
    pub command: String,
    pub output: CmdOutput,
}

#[derive(Debug)]
pub struct FailedCommandStatus {
    pub command: String,
    pub status: ExitStatus,
}

#[derive(Debug, Error)]
pub enum CmdOutputErr {
    #[error(transparent)]
    DecodeError(#[from] std::string::FromUtf8Error),
}
