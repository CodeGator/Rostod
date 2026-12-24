//! Installing a downloaded update. A running program cannot be replaced, so a copy of Rostod in the temporary files
//! (the "helper") does it: it waits for Rostod to close, runs the installer with only its progress bar, and starts
//! Rostod again, telling it how it went.

use std::fs::File;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::RegKey;

use super::download::{self, Ready};

/// The argument that makes Rostod the helper; the job file follows it.
pub const INSTALL: &str = "--install-update";
/// The argument Rostod is started with afterwards; the report follows it.
pub const AFTER: &str = "--after-update";

/// The files of an update, in its folder with the installer.
pub(super) const HELPER: &str = "rostod-update.exe";
pub(super) const JOB: &str = "job.json";
pub(super) const REPORT: &str = "report.json";
pub(super) const LOG: &str = "install.log";

/// What Rostod is called as a running program.
const PROGRAM: &str = "rostod.exe";
/// Where the installer writes the folder it installed to (`installer/rostod.wxs`).
const REGISTRY_KEY: &str = r"Software\CodeGator\Rostod";
const REGISTRY_VALUE: &str = "InstallFolder";
/// The longest the helper waits for Rostod to close.
const CLOSING: Duration = Duration::from_secs(120);
/// How old an update's folder is before another start deletes it.
const STALE: Duration = Duration::from_secs(24 * 60 * 60);
/// The longest `tasklist` may take.
const TASKLIST: Duration = Duration::from_secs(30);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What the helper is to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub version: String,
    pub installer: PathBuf,
    pub sha256: download::Sha256Sum,
    /// The program to start again.
    pub app: PathBuf,
    /// The running Rostod, which has to close first.
    pub pid: u32,
    /// When that Rostod started (see [`start_of`]), so that a later process with the same pid is not waited for.
    pub started: u64,
}

/// How the installing went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Installed,
    /// Installed, but Windows has to restart to finish.
    RestartNeeded,
    Cancelled,
    /// Why not.
    Failed(String),
}

/// What the helper tells the Rostod it starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub version: String,
    pub outcome: Outcome,
    /// The installer's own account of it.
    pub log: PathBuf,
}

impl Report {
    /// What to tell the user of how it went, or nothing if all went well.
    pub fn message(&self) -> Option<String> {
        let version = &self.version;
        match &self.outcome {
            Outcome::Installed => None,
            Outcome::RestartNeeded => Some(format!(
                "Restart Windows to finish. Rostod {version} is installed once Windows has restarted."
            )),
            Outcome::Cancelled => Some(format!(
                "The update was cancelled. Rostod {version} was not installed: the installation was \
                 cancelled, or the administrator's permission was not given. You still have the \
                 version you had."
            )),
            Outcome::Failed(why) => {
                let log = if self.log.is_file() {
                    format!("\n\nThe installer's log:\n{}", self.log.display())
                } else {
                    String::new()
                };
                Some(format!(
                    "The update failed. Rostod {version} was not installed. You still have the \
                     version you had.\n\n{why}{log}"
                ))
            }
        }
    }
}

/// Whether the program running is the installed one, which an installer can replace. A portable or development copy
/// is not.
pub fn installed_here() -> bool {
    let Ok(program) = std::env::current_exe() else {
        return false;
    };
    install_folder().is_some_and(|folder| is_installed(&program, &folder))
}

/// Where the installer last put Rostod, which it writes to the registry.
fn install_folder() -> Option<PathBuf> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(REGISTRY_KEY, KEY_READ)
        .and_then(|key| key.get_value::<String, _>(REGISTRY_VALUE))
        .ok()
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
}

/// A path as it is compared: with `\` for `/`, no trailing separator, and no regard for case.
fn plain(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Whether `program` is the one the installer put in `folder`.
fn is_installed(program: &Path, folder: &Path) -> bool {
    plain(program) == plain(&folder.join(PROGRAM))
}

/// A program that comes with Windows. The folder is asked of Windows, not read from an environment variable that
/// the user (or something running as them) can change to name another program, which `msiexec` would then run.
fn system_program(name: &str) -> std::io::Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut folder = [0u16; 260];
    // SAFETY: `folder` is the buffer the call is given, and it writes no more than its length.
    let length = unsafe { GetSystemDirectoryW(Some(&mut folder)) } as usize;
    if length == 0 || length >= folder.len() {
        return Err(std::io::Error::other("Windows' folder is not known"));
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&folder[..length])).join(name))
}

/// The ids of the processes in what `tasklist /FO CSV /NH` printed. Lines of other kinds (it says so when there is
/// none) are passed over.
fn process_ids(listed: &str) -> Vec<u32> {
    listed
        .lines()
        .filter(|line| line.starts_with('"'))
        .filter_map(|line| line.split("\",\"").nth(1)?.parse().ok())
        .collect()
}

/// Why Windows could not say what is running.
#[derive(Debug)]
pub enum ListError {
    /// `tasklist` could not be started.
    Start(std::io::Error),
    /// It did not answer in time.
    TooSlow,
    /// It answered with an error, which is what it said.
    Failed(String),
}

impl std::fmt::Display for ListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ListError::Start(why) => write!(f, "{why}"),
            ListError::TooSlow => write!(f, "Windows took too long to answer"),
            ListError::Failed(said) => write!(f, "{said}"),
        }
    }
}

impl std::error::Error for ListError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ListError::Start(why) => Some(why),
            _ => None,
        }
    }
}

/// The processes `tasklist` finds with `filter`.
fn listed(filter: &str) -> Result<Vec<u32>, ListError> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child =
        std::process::Command::new(system_program("tasklist.exe").map_err(ListError::Start)?)
            .args(["/FO", "CSV", "/NH", "/FI", filter])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(ListError::Start)?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| ListError::Failed("Windows gave no answer".into()))?;
    // Read as it comes, so a full pipe cannot hold `tasklist` up.
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < TASKLIST => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                // Not left running, nor its reader waiting for it.
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(ListError::TooSlow);
            }
            Err(e) => return Err(ListError::Start(e)),
        }
    };
    let bytes = reader.join().unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    if status.success() {
        Ok(process_ids(&text))
    } else {
        Err(ListError::Failed(text.trim().to_string()))
    }
}

/// Whether another copy of Rostod is running.
///
/// # Errors
///
/// If Windows cannot be asked.
pub fn others_running() -> Result<bool, ListError> {
    let ours = std::process::id();
    let running = listed(&format!("IMAGENAME eq {PROGRAM}"))?;
    Ok(running.iter().any(|&id| id != ours))
}

fn write(path: &Path, what: &impl Serialize) -> std::io::Result<()> {
    std::fs::write(
        path,
        serde_json::to_vec(what).map_err(std::io::Error::other)?,
    )
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Put the helper beside the downloaded installer, with its job. Gives the helper and the job file.
///
/// # Errors
///
/// If the files cannot be written.
pub fn prepare(ready: &Ready) -> std::io::Result<(PathBuf, PathBuf)> {
    let app = std::env::current_exe()?;
    let helper = ready.folder.join(HELPER);
    std::fs::copy(&app, &helper)?;
    let job = ready.folder.join(JOB);
    write(
        &job,
        &Job {
            version: ready.version.clone(),
            installer: ready.installer.clone(),
            sha256: ready.sha256,
            app,
            pid: std::process::id(),
            started: start_of(std::process::id()).unwrap_or(0),
        },
    )?;
    Ok((helper, job))
}

/// Start the helper, which goes on after Rostod has closed.
///
/// # Errors
///
/// If it cannot be started.
pub fn launch(helper: &Path, job: &Path) -> std::io::Result<()> {
    std::process::Command::new(helper)
        .arg(INSTALL)
        .arg(job)
        // Not the update's folder, which could then not be deleted.
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(drop)
}

/// What the installer's exit code means.
fn outcome_of(code: Option<i32>) -> Outcome {
    match code {
        Some(0) => Outcome::Installed,
        // ERROR_SUCCESS_REBOOT_REQUIRED.
        Some(3010) => Outcome::RestartNeeded,
        // ERROR_INSTALL_USEREXIT.
        Some(1602) => Outcome::Cancelled,
        // ERROR_INSTALL_ALREADY_RUNNING.
        Some(1618) => Outcome::Failed(
            "Windows is installing something else. Try again when it has finished.".into(),
        ),
        Some(code) => Outcome::Failed(format!(
            "The installer stopped with error {code}. This also happens when the \
             administrator's permission is not given."
        )),
        None => Outcome::Failed("The installer was stopped.".into()),
    }
}

/// Open `path` for reading so that no one can change or replace it while it is held.
fn hold(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ, and nothing else.
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
}

/// Run the installer of `job`, if it is still the file that was checked. `run` is given the installer and the log,
/// and gives the exit code.
fn install(
    job: &Job,
    log: &Path,
    others: impl FnOnce() -> Result<bool, ListError>,
    run: impl FnOnce(&Path, &Path) -> std::io::Result<Option<i32>>,
) -> Outcome {
    let failed = Outcome::Failed;
    match others() {
        Ok(false) => {}
        Ok(true) => return failed("Another copy of Rostod was running.".into()),
        Err(e) => return failed(format!("Windows could not list what is running: {e}")),
    }
    // Held until the installer has finished with it.
    let held = hold(&job.installer);
    let sum = held.as_ref().ok().map(download::sha256_of);
    match sum {
        Some(Ok(sum)) if sum == job.sha256 => {}
        Some(Ok(_)) => return failed("The installer was changed after it was checked.".into()),
        _ => return failed("The downloaded installer could not be read.".into()),
    }
    match run(&job.installer, log) {
        Ok(code) => outcome_of(code),
        Err(e) => failed(format!("The installer could not be started: {e}")),
    }
}

/// Windows' installer, with its progress bar and no questions of its own. It asks for an administrator's permission
/// itself.
fn run_installer(installer: &Path, log: &Path) -> std::io::Result<Option<i32>> {
    let status = std::process::Command::new(system_program("msiexec.exe")?)
        .arg("/i")
        .arg(installer)
        .args(["/passive", "/norestart", "/l*v"])
        .arg(log)
        .status()?;
    Ok(status.code())
}

/// When the process `pid` started, as Windows counts it (a `FILETIME`), or `None` if there is no such process or it
/// cannot be asked. A pid is reused once its process has ended; with the time, a process is told from a later one that
/// has the same pid.
fn start_of(pid: u32) -> Option<u64> {
    // SAFETY: no pointers; the handle that comes back is ours, and is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let started = process_start(process);
    // SAFETY: `process` was opened above and is closed once, here.
    let _ = unsafe { CloseHandle(process) };
    started
}

/// When the open process `process` started.
fn process_start(process: HANDLE) -> Option<u64> {
    let mut created = FILETIME::default();
    let (mut ended, mut kernel, mut user) = (created, created, created);
    // SAFETY: `process` is open with the right to ask this, and the four values are ones the call fills in.
    unsafe { GetProcessTimes(process, &mut created, &mut ended, &mut kernel, &mut user) }
        .ok()
        .map(|()| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Wait up to `patience` for the process `pid`, which started at `started` (see [`start_of`]; 0 if that was not
/// known), to end. False if it is still there. A process that is not there, or is another one that has the pid now,
/// is as good as ended.
fn wait_until_gone(pid: u32, started: u64, patience: Duration) -> bool {
    // SAFETY: no pointers; the handle that comes back is ours, and is closed below.
    let opened = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
    };
    // No such process; or one that is not Rostod's to open, which Rostod, run by the same user, cannot be.
    let Ok(process) = opened else {
        return true;
    };
    let still_ours = started == 0 || process_start(process) == Some(started);
    let gone = !still_ours
        // SAFETY: `process` is open with the right to wait for it.
        || unsafe { WaitForSingleObject(process, u32::try_from(patience.as_millis()).unwrap_or(u32::MAX)) }
            == WAIT_OBJECT_0;
    // SAFETY: `process` was opened above and is closed once, here.
    let _ = unsafe { CloseHandle(process) };
    gone
}

/// The helper's whole work.
pub fn run_helper(job_file: &Path) {
    let (Some(job), Some(folder)) = (read::<Job>(job_file), job_file.parent()) else {
        return;
    };
    // Only what Rostod itself prepared in an update's folder: the argument is anyone's to give.
    if !is_update_job(job_file, &job) {
        return;
    }
    // A Rostod that does not close is left alone: nothing is installed.
    if !wait_until_gone(job.pid, job.started, CLOSING) {
        return;
    }
    let log = folder.join(LOG);
    let outcome = install(&job, &log, others_running, run_installer);
    let report = folder.join(REPORT);
    let told = write(
        &report,
        &Report {
            version: job.version,
            outcome,
            log,
        },
    );
    let mut again = std::process::Command::new(&job.app);
    if let Some(home) = job.app.parent() {
        again.current_dir(home);
    }
    if told.is_ok() {
        again.arg(AFTER).arg(&report);
    }
    if let Err(e) = again.spawn() {
        crate::notice::show_and_wait(format!(
            "Rostod could not be started again.\n\n{}\n\n{e}",
            job.app.display()
        ));
    }
}

/// Whether `job` is one that [`prepare`] made: in a folder made for an update, with its installer beside it.
fn is_update_job(job_file: &Path, job: &Job) -> bool {
    let Some(folder) = job_file.parent() else {
        return false;
    };
    is_update_folder(folder)
        && job
            .installer
            .parent()
            .is_some_and(|p| plain(p) == plain(folder))
}

/// Whether `folder` is one made for an update.
fn is_update_folder(folder: &Path) -> bool {
    folder
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(download::FOLDER))
        && folder
            .parent()
            .is_some_and(|p| plain(p) == plain(&std::env::temp_dir()))
}

/// Read the report the helper left, once. The update's files are deleted a little later, when the helper has ended;
/// the log is kept unless all went well.
pub fn take_report(path: &Path) -> Option<Report> {
    // A report is one the helper left in an update's folder, whatever path is given.
    let folder = path.parent().filter(|f| is_update_folder(f))?;
    let report: Report = read(path)?;
    let _ = std::fs::remove_file(path);
    let (folder, well) = (folder.to_path_buf(), report.outcome == Outcome::Installed);
    std::thread::spawn(move || {
        for _ in 0..10 {
            std::thread::sleep(Duration::from_secs(1));
            if well {
                download::discard(&folder);
                if !folder.exists() {
                    break;
                }
            } else {
                let helper = folder.join(HELPER);
                let _ = std::fs::remove_file(folder.join(JOB));
                if let Ok(entries) = std::fs::read_dir(&folder) {
                    for entry in entries.flatten() {
                        if entry.path().extension().is_some_and(|e| e == "msi") {
                            let _ = std::fs::remove_file(entry.path());
                        }
                    }
                }
                if std::fs::remove_file(&helper).is_ok() || !helper.exists() {
                    break;
                }
            }
        }
    });
    Some(report)
}

/// Delete what earlier updates left in the temporary files, once it is old enough that no update can still be using
/// it.
pub fn tidy() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok())
            .is_some_and(|age| age > STALE);
        let path = entry.path();
        if old && is_update_folder(&path) && entry.file_type().is_ok_and(|t| t.is_dir()) {
            download::discard(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(dir: &Path) -> Job {
        std::fs::create_dir_all(dir).unwrap();
        let installer = dir.join("Rostod-9.0.0-x64.msi");
        std::fs::write(&installer, b"installer").unwrap();
        Job {
            version: "9.0.0".into(),
            sha256: download::sha256_of(&b"installer"[..]).unwrap(),
            installer,
            app: dir.join(PROGRAM),
            pid: 1,
            started: 0,
        }
    }

    /// A folder that is named as an update's is.
    fn update_scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "{}test-{tag}-{}",
            download::FOLDER,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rostod-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn only_the_installed_program_is_updated() {
        // As the installer writes it, with the backslash at the end.
        let folder = Path::new("D:\\Apps\\Rostod\\");
        assert!(is_installed(
            Path::new(r"D:\Apps\Rostod\rostod.exe"),
            folder
        ));
        assert!(is_installed(
            Path::new(r"d:/apps/rostod/ROSTOD.EXE"),
            folder
        ));
        for elsewhere in [
            r"C:\Program Files\Rostod\rostod.exe",
            r"D:\Apps\Rostod-portable\rostod.exe",
            r"D:\src\Rostod\target\release\rostod.exe",
        ] {
            assert!(!is_installed(Path::new(elsewhere), folder), "{elsewhere}");
        }
        // The tests are a development copy.
        assert!(!installed_here());
    }

    #[test]
    fn processes_are_read_from_tasklist() {
        let listed = "\"rostod.exe\",\"41\",\"Console\",\"1\",\"90,112 K\"\r\n\
                      \"rostod.exe\",\"7\",\"Console\",\"1\",\"1 K\"\r\n";
        assert_eq!(process_ids(listed), [41, 7]);
        assert!(process_ids("INFO: No tasks are running which match.\r\n").is_empty());
    }

    #[test]
    fn windows_is_asked_what_is_running() {
        let ours = std::process::id();
        assert!(listed(&format!("PID eq {ours}")).unwrap().contains(&ours));
        assert!(listed("IMAGENAME eq no-such-program.exe")
            .unwrap()
            .is_empty());
    }

    /// A program that runs for a while, and for as long as it is wanted.
    fn lingering() -> std::process::Child {
        std::process::Command::new(system_program("ping.exe").unwrap())
            .args(["-n", "30", "127.0.0.1"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn a_process_is_waited_for_only_while_it_is_the_one_that_was_running() {
        let patience = Duration::from_millis(150);
        let mut child = lingering();
        let started = start_of(child.id()).expect("a running process has a start");
        assert_ne!(started, 0);
        // The one asked after is still there.
        assert!(!wait_until_gone(child.id(), started, patience));
        // The same pid with another start is another process, which nothing waits for.
        assert!(wait_until_gone(child.id(), started + 1, patience));
        // Not known when it started: it is waited for all the same.
        assert!(!wait_until_gone(child.id(), 0, patience));
        // Once it has ended there is nothing to wait for.
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(wait_until_gone(child.id(), started, Duration::from_secs(5)));
        // This very process has a start too, and it began before the child it made.
        assert!(start_of(std::process::id()).is_some_and(|ours| ours <= started));
    }

    #[test]
    fn the_wait_ends_when_the_process_does() {
        let mut child = lingering();
        let (pid, started) = (child.id(), start_of(child.id()).unwrap());
        let ender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            child.kill().unwrap();
            child.wait().unwrap();
        });
        assert!(wait_until_gone(pid, started, Duration::from_secs(20)));
        ender.join().unwrap();
    }

    #[test]
    fn the_installers_answer_is_understood() {
        assert_eq!(outcome_of(Some(0)), Outcome::Installed);
        assert_eq!(outcome_of(Some(3010)), Outcome::RestartNeeded);
        assert_eq!(outcome_of(Some(1602)), Outcome::Cancelled);
        for (code, why) in [(Some(1618), "something else"), (Some(1603), "1603")] {
            match outcome_of(code) {
                Outcome::Failed(said) => assert!(said.contains(why), "{said}"),
                other => panic!("{code:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn the_installer_runs_only_if_it_is_the_one_checked_and_nothing_else_is_running() {
        let dir = scratch("install");
        let job = job(&dir);
        let log = dir.join(LOG);
        let ran = std::cell::Cell::new(0);
        let run = |installer: &Path, _: &Path| {
            ran.set(ran.get() + 1);
            // It cannot be written to while it is being installed.
            assert!(std::fs::write(installer, b"another").is_err());
            Ok(Some(0))
        };
        assert_eq!(install(&job, &log, || Ok(false), run), Outcome::Installed);
        assert_eq!(ran.get(), 1);
        let never = |_: &Path, _: &Path| -> std::io::Result<Option<i32>> { panic!("run") };
        assert!(matches!(
            install(&job, &log, || Ok(true), never),
            Outcome::Failed(why) if why.contains("Another copy")
        ));
        std::fs::write(&job.installer, b"another").unwrap();
        assert!(matches!(
            install(&job, &log, || Ok(false), never),
            Outcome::Failed(why) if why.contains("changed")
        ));
        std::fs::remove_file(&job.installer).unwrap();
        assert!(matches!(
            install(&job, &log, || Ok(false), never),
            Outcome::Failed(why) if why.contains("could not be read")
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_job_and_the_report_survive_their_files_and_a_report_is_read_once() {
        let dir = update_scratch("report");
        let job = job(&dir);
        let file = dir.join(JOB);
        write(&file, &job).unwrap();
        assert_eq!(read::<Job>(&file), Some(job.clone()));
        let report = Report {
            version: job.version,
            outcome: Outcome::Failed("why".into()),
            log: dir.join(LOG),
        };
        let file = dir.join(REPORT);
        write(&file, &report).unwrap();
        assert_eq!(take_report(&file), Some(report));
        assert_eq!(take_report(&file), None);
        assert!(is_update_job(&file.with_file_name(JOB), &job_of(&dir)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn job_of(dir: &Path) -> Job {
        Job {
            version: "9.0.0".into(),
            sha256: download::Sha256Sum::default(),
            installer: dir.join("Rostod-9.0.0-x64.msi"),
            app: dir.join(PROGRAM),
            pid: 1,
            started: 0,
        }
    }

    #[test]
    fn only_what_an_update_prepared_is_run_or_read() {
        // A job or a report anywhere else is not one, however well formed.
        let elsewhere = scratch("elsewhere");
        let other = job(&elsewhere);
        write(&elsewhere.join(JOB), &other).unwrap();
        assert!(!is_update_job(&elsewhere.join(JOB), &other));
        let report = Report {
            version: other.version.clone(),
            outcome: Outcome::Installed,
            log: elsewhere.join(LOG),
        };
        write(&elsewhere.join(REPORT), &report).unwrap();
        assert_eq!(take_report(&elsewhere.join(REPORT)), None);
        assert!(elsewhere.join(REPORT).exists(), "and it is not deleted");
        std::fs::remove_dir_all(&elsewhere).unwrap();
        // In an update's folder, but with an installer from somewhere else.
        let ours = update_scratch("job");
        let mut stray = job_of(&ours);
        assert!(is_update_job(&ours.join(JOB), &stray));
        stray.installer = PathBuf::from(r"C:\elsewhereny.msi");
        assert!(!is_update_job(&ours.join(JOB), &stray));
    }

    #[test]
    fn the_user_is_told_of_everything_but_success() {
        let report = |outcome| Report {
            version: "9.0.0".into(),
            outcome,
            log: PathBuf::from("no-such-log.txt"),
        };
        assert_eq!(report(Outcome::Installed).message(), None);
        for (outcome, said) in [
            (Outcome::RestartNeeded, "Restart Windows"),
            (Outcome::Cancelled, "cancelled"),
            (Outcome::Failed("because".into()), "because"),
        ] {
            let message = report(outcome).message().expect("something to say");
            assert!(
                message.contains(said) && message.contains("9.0.0"),
                "{message}"
            );
        }
    }
}
