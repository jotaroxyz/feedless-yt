use std::{
    io,
    process::{Child, Command},
};

use anyhow::Result;

pub(crate) struct OwnedChild {
    pub child: Child,
    terminated: bool,
    #[cfg(windows)]
    job: std::os::windows::io::OwnedHandle,
    #[cfg(unix)]
    group: i32,
}

impl OwnedChild {
    pub(crate) fn spawn(command: &mut Command) -> Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        let job = new_job()?;
        let child = command.spawn()?;
        #[cfg(windows)]
        {
            let mut child = child;
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
            // shortcut: descendants can escape before assignment; use atomic job-list spawning when stable Rust supports it.
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0
            {
                let error = io::Error::last_os_error();
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.into());
            }
            Ok(Self {
                child,
                job,
                terminated: false,
            })
        }
        #[cfg(not(windows))]
        {
            #[cfg(unix)]
            let group = child.id() as i32;
            Ok(Self {
                child,
                terminated: false,
                #[cfg(unix)]
                group,
            })
        }
    }

    pub(crate) fn terminate(&mut self) -> Result<()> {
        if self.terminated {
            return Ok(());
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::JobObjects::TerminateJobObject;
            if unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) } == 0 {
                let error = io::Error::last_os_error();
                let _ = self.child.kill();
                let _ = self.child.wait();
                return Err(error.into());
            }
        }
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            if unsafe { kill(-self.group, 9) } != 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(3) {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    return Err(error.into());
                }
            }
        }
        #[cfg(not(any(windows, unix)))]
        if self.child.try_wait()?.is_none() {
            self.child.kill()?;
        }
        self.child.wait()?;
        self.terminated = true;
        Ok(())
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.terminate();
    }
}

#[cfg(windows)]
fn new_job() -> io::Result<std::os::windows::io::OwnedHandle> {
    use std::{
        mem::{size_of, zeroed},
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    };
    use windows_sys::Win32::System::JobObjects::{
        CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            &limits as *const _ as *const _,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminates_and_reaps_a_synthetic_child() {
        #[cfg(windows)]
        let mut command = {
            let mut command = Command::new("cmd.exe");
            command.args(["/D", "/C", "ping -n 30 127.0.0.1 >NUL"]);
            command
        };
        #[cfg(not(windows))]
        let mut command = {
            let mut command = Command::new("sh");
            command.args(["-c", "sleep 30 & wait"]);
            command
        };
        let mut child = OwnedChild::spawn(&mut command).unwrap();
        child.terminate().unwrap();
        assert!(child.child.try_wait().unwrap().is_some());
        child.terminate().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn synthetic_tree_helper() {
        if std::env::var_os("FEEDLESS_SYNTHETIC_TREE").is_none() {
            return;
        }
        use std::io::Write;
        let mut descendant = Command::new("cmd.exe")
            .args(["/D", "/C", "ping -n 30 127.0.0.1 >NUL"])
            .spawn()
            .unwrap();
        println!("synthetic-descendant={}", descendant.id());
        std::io::stdout().flush().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(30));
        let _ = descendant.wait();
    }

    #[cfg(windows)]
    #[test]
    fn terminates_descendants_as_well_as_the_parent() {
        use std::{
            io::{BufRead, BufReader},
            os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::Stdio,
        };
        use windows_sys::Win32::{
            Foundation::WAIT_OBJECT_0,
            System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
        };
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "platform::process::tests::synthetic_tree_helper",
                "--nocapture",
            ])
            .env("FEEDLESS_SYNTHETIC_TREE", "1")
            .stdout(Stdio::piped());
        let mut child = OwnedChild::spawn(&mut command).unwrap();
        let stdout = child.child.stdout.take().unwrap();
        let pid = BufReader::new(stdout)
            .lines()
            .map(|line| line.unwrap())
            .find_map(|line| {
                line.split_once("synthetic-descendant=")
                    .and_then(|(_, id)| id.trim().parse::<u32>().ok())
            })
            .expect("helper publishes its descendant PID");
        let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        assert!(!raw.is_null());
        let descendant = unsafe { OwnedHandle::from_raw_handle(raw) };
        child.terminate().unwrap();
        assert_eq!(
            unsafe { WaitForSingleObject(descendant.as_raw_handle(), 2000) },
            WAIT_OBJECT_0
        );
    }

    #[test]
    fn missing_executable_is_an_error() {
        assert!(
            OwnedChild::spawn(&mut Command::new("feedless-nonexistent-synthetic-helper")).is_err()
        );
    }
}
