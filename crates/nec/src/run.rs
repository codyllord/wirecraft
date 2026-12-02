//! Run an engine on a deck. nec2++ and nec2c both take `-i<deck> -o<listing>`.

use crate::{parse, Error, FreqResult};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(60);
/// Extra allowance per frequency: a long wire over real ground passes 60 s on a big sweep.
const TIMEOUT_PER_POINT: Duration = Duration::from_secs(1);
/// Where scripts/build-necpp.sh installs, relative to $HOME.
const NECPP_UNDER_HOME: &str = ".local/opt/necpp-2.3.5/bin/nec2++";

/// Engine file name, as shipped beside the app in a release archive.
const BUNDLED: &str = if cfg!(windows) {
    "nec2++.exe"
} else {
    "nec2++"
};

/// `$WIRECRAFT_NEC_ENGINE`, else nec2++ beside this executable (a release
/// archive or macOS app bundle), else the pinned necpp build.
pub fn default_engine() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    pick_engine(
        std::env::var_os("WIRECRAFT_NEC_ENGINE").map(PathBuf::from),
        exe_dir.as_deref(),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

fn pick_engine(env: Option<PathBuf>, exe_dir: Option<&Path>, home: Option<PathBuf>) -> PathBuf {
    if let Some(path) = env {
        return path;
    }
    if let Some(bundled) = exe_dir.map(|d| d.join(BUNDLED)).filter(|p| p.is_file()) {
        return bundled;
    }
    home.unwrap_or_default().join(NECPP_UNDER_HOME)
}

fn wait(
    engine: &Path,
    deck_path: &Path,
    out_path: &Path,
    timeout: Duration,
) -> Result<ExitStatus, Error> {
    let mut child = Command::new(engine)
        .arg("-i")
        .arg(deck_path)
        .arg("-o")
        .arg(out_path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Error::Engine(format!("cannot start {}: {e}", engine.display())))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            // a failed run is diagnosed from the listing, which says why
            Ok(Some(status)) => return Ok(status),
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(2));
            }
            other => {
                // best effort: the run is already being reported as failed
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Engine(match other {
                    Err(e) => format!("waiting failed: {e}"),
                    _ => format!("no result after {timeout:?}"),
                }));
            }
        }
    }
}

/// Run `deck` through `engine` and parse what it writes.
pub fn run(engine: &Path, deck: &str) -> Result<Vec<FreqResult>, Error> {
    run_points(engine, deck, 1)
}

/// `run` with the time limit scaled for a deck covering `points` frequencies.
pub(crate) fn run_points(engine: &Path, deck: &str, points: u32) -> Result<Vec<FreqResult>, Error> {
    static SERIAL: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "antenna-nec-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).map_err(|e| Error::Engine(format!("{}: {e}", dir.display())))?;
    let result = run_in(engine, deck, &dir, TIMEOUT + TIMEOUT_PER_POINT * points);
    // leftover temp files are not worth failing a good run over
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn run_in(
    engine: &Path,
    deck: &str,
    dir: &Path,
    timeout: Duration,
) -> Result<Vec<FreqResult>, Error> {
    let (deck_path, out_path) = (dir.join("model.nec"), dir.join("model.out"));
    std::fs::write(&deck_path, deck).map_err(|e| Error::Engine(e.to_string()))?;
    let status = wait(engine, &deck_path, &out_path, timeout)?;
    let listing = std::fs::read_to_string(&out_path)
        .map_err(|e| Error::Engine(format!("no listing ({status}): {e}")))?;
    if let Some(at) = listing.find("Runtime Error") {
        let why: Vec<&str> = listing[at..]
            .lines()
            .skip(1)
            .take(1)
            .map(str::trim)
            .collect();
        return Err(Error::Engine(why.join(" ")));
    }
    // checked after the listing, which gives a better reason when it has one
    if !status.success() {
        return Err(Error::Engine(format!("engine failed: {status}")));
    }
    parse(&listing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_lookup_order() {
        let dir = std::env::temp_dir().join(format!("wirecraft-pick-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let home = Some(PathBuf::from("/home/x"));
        let pinned = PathBuf::from("/home/x").join(NECPP_UNDER_HOME);
        // nothing beside the exe: the pinned build
        assert_eq!(pick_engine(None, Some(&dir), home.clone()), pinned);
        std::fs::write(dir.join(BUNDLED), "").unwrap();
        // bundled engine wins over the pinned build, env wins over both
        assert_eq!(
            pick_engine(None, Some(&dir), home.clone()),
            dir.join(BUNDLED)
        );
        let env = PathBuf::from("/opt/nec2c");
        assert_eq!(pick_engine(Some(env.clone()), Some(&dir), home), env);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
