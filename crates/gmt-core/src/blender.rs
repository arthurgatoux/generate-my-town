//! Blender optionnel, headless et enfermé par `sandbox-exec` (macOS).

use crate::config::Config;
use anyhow::{Context, bail};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const PROPS_SCRIPT: &str = include_str!("../../../assets/blender/make_props.py");

pub fn find(cfg: &Config) -> Option<PathBuf> {
    let from_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(format!("blender{}", std::env::consts::EXE_SUFFIX)));
    cfg.blender_path
        .clone()
        .into_iter()
        .chain(from_path)
        .chain([PathBuf::from(
            "/Applications/Blender.app/Contents/MacOS/Blender",
        )])
        .find(|p| p.is_file())
}

fn quoted(p: &Path) -> String {
    format!(
        "\"{}\"",
        p.display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}

/// Ni réseau, ni sous-processus, ni accès à /Users hors du dossier de travail.
fn profile(blender: &Path, work: &Path) -> String {
    let (b, w) = (quoted(blender), quoted(work));
    format!(
        "(version 1)\n(allow default)\n(deny network*)\n(deny appleevent-send)\n\
(deny process-exec*)\n(allow process-exec* (literal {b}))\n\
(deny file-read-data (subpath \"/Users\") (subpath \"/Volumes\"))\n\
(deny file-write*)\n(allow file-read* file-read-data (subpath {w}))\n\
(allow file-write* (subpath {w}) (literal \"/dev/null\"))\n"
    )
}

/// Exécute `script` avec `work` comme seul dossier modifiable ; renvoie la fin du journal.
pub fn run(blender: &Path, script: &str, work: &Path, timeout: Duration) -> anyhow::Result<String> {
    if !cfg!(target_os = "macos") {
        bail!(
            "run_blender_script n'est pris en charge que sur macOS (bac à sable `sandbox-exec` requis ; Linux et Windows : pas de bac à sable équivalent)"
        );
    }
    std::fs::create_dir_all(work.join("tmp"))?;
    let work = work.canonicalize()?;
    let blender = blender.canonicalize().context("Blender introuvable")?;
    let script_path = work.join("script.py");
    std::fs::write(&script_path, script)?;
    let log = work.join("blender.log");
    let out = std::fs::File::create(&log)?;
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .arg("-p")
        .arg(profile(&blender, &work))
        .arg(&blender)
        .args([
            "--background",
            "--factory-startup",
            "--python-exit-code",
            "1",
            "--python",
        ])
        .arg(&script_path)
        .current_dir(&work)
        // Environnement vide : aucune clé ni variable de l'utilisateur.
        .env_clear()
        .env("HOME", &work)
        .env("TMPDIR", work.join("tmp"))
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out)
        .spawn()
        .context("lancement de Blender")?;
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if start.elapsed() > timeout {
            child.kill()?;
            child.wait()?;
            bail!("Blender arrêté après {} s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let text = String::from_utf8_lossy(&std::fs::read(&log)?).into_owned();
    let tail: String = text
        .chars()
        .skip(text.chars().count().saturating_sub(4000))
        .collect();
    anyhow::ensure!(status.success(), "Blender a échoué ({status}) :\n{tail}");
    Ok(tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_escapes_paths() {
        let p = profile(Path::new("/a/b\"c"), Path::new("/w"));
        assert!(p.contains(r#"(literal "/a/b\"c")"#));
        assert!(p.contains("(deny network*)"));
    }

    /// Nécessite Blender : `cargo test -p gmt-core sandbox -- --ignored`
    #[test]
    #[ignore]
    fn sandbox_blocks_network_and_outside_writes() {
        let blender = find(&Config::default()).expect("Blender absent");
        // Sous /Users, comme un vrai projet : le refus de lecture ne doit pas l'inclure.
        let work = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../target/gmt-sbx-{}", std::process::id()));
        let outside = std::env::temp_dir().join(format!("gmt-out-{}", std::process::id()));
        let script = format!(
            "import socket, subprocess, os\n\
open('inside.txt','w').write('ok')\n\
def refused(f):\n    try:\n        f()\n    except (OSError, PermissionError):\n        return True\n    return False\n\
assert refused(lambda: open({outside:?},'w'))\n\
assert refused(lambda: socket.create_connection(('1.1.1.1',80),2))\n\
assert refused(lambda: subprocess.run(['/bin/ls']))\n\
assert refused(lambda: os.listdir('/Users') and open(os.path.join({home:?},'.zshrc')).read())\n",
            outside = outside.display().to_string(),
            home = dirs::home_dir().unwrap().display().to_string(),
        );
        run(&blender, &script, &work, Duration::from_secs(120)).unwrap();
        assert!(work.join("inside.txt").exists() && !outside.exists());
        std::fs::remove_dir_all(work).unwrap();
    }
}
