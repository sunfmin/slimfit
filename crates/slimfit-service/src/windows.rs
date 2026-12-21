//! Windows process trees. Assign children to a job before their first
//! instruction so even short-lived wrappers cannot orphan test processes.
use anyhow::{Context, Result};
use process_wrap::std::{ChildWrapper, CommandWrap, JobObject, JobObjectChild};
use std::os::windows::io::{AsHandle, AsRawHandle};
use std::process::{Command, ExitStatus};
use windows_sys::Win32::System::JobObjects::{
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, QueryInformationJobObject,
};

pub type Child = Box<dyn ChildWrapper>;

pub fn spawn(command: Command) -> std::io::Result<Child> {
    CommandWrap::from(command).wrap(JobObject).spawn()
}

/// CPU and peak committed memory for the whole job including finished children.
pub fn usage(child: &Child) -> Result<(f64, u64)> {
    let job = (&**child as &dyn std::any::Any).downcast_ref::<JobObjectChild>().context("missing job")?;
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: job keeps the handle valid. The buffer is the requested structure.
    let ok = unsafe {
        QueryInformationJobObject(
            job.job_handle().as_handle().as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut times = windows_sys::Win32::System::JobObjects::JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    // SAFETY: as above, with the basic accounting information buffer.
    let ok = unsafe {
        QueryInformationJobObject(
            job.job_handle().as_handle().as_raw_handle(),
            windows_sys::Win32::System::JobObjects::JobObjectBasicAccountingInformation,
            (&raw mut times).cast(),
            size_of_val(&times) as u32,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(((times.TotalKernelTime + times.TotalUserTime) as f64 / 1e7, info.PeakJobMemoryUsed as u64))
}

pub fn timed(command: Command) -> Result<(ExitStatus, f64)> {
    let mut child = spawn(command)?;
    let status = child.wait()?;
    Ok((status, usage(&child)?.0))
}

pub fn link(target: &Path, dest: &Path, directory: bool) -> std::io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    if directory { symlink_dir(target, dest) } else { symlink_file(target, dest) }
}

use std::path::Path;

#[test]
fn windows_job_accounts_for_the_shell_and_kills_a_timed_out_tree() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "exit 0"]);
    let (status, seconds) = timed(cmd).unwrap();
    assert!(status.success() && seconds >= 0.0);
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "sleep 20"]);
    let mut tree = spawn(cmd).unwrap();
    let start = std::time::Instant::now();
    let code = crate::select::memory::wait(&mut tree, Some(0.2)).unwrap();
    assert_eq!(code, crate::select::memory::TIMED_OUT);
    assert!(start.elapsed().as_secs() < 10);
}
