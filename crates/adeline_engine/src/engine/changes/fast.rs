//! Reading a changed file without starting Git: the file's text at `HEAD` comes
//! from a `git cat-file --batch` process kept per project, and is diffed in
//! process against the working tree. `read` answers only where its patch shows
//! what `git diff` shows, and leaves everything else to the Git command line.

use super::{GIT_RUNS, LIMIT, added_patch, binary, is_binary, read_capped, too_large};
use adeline_core::protocol::{Change, ChangeFile, ChangeStatus};
use similar::{Algorithm, ChangeTag, TextDiff};
use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    fmt::Write as _,
    io::{self, BufRead as _, BufReader, Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Stdio},
    sync::{LazyLock, Mutex, PoisonError},
    time::Duration,
};

/// What the engine's current listing says about a path: the commit its
/// changes are against, and the change itself, or `None` for an unchanged
/// file.
#[derive(Debug)]
pub(in crate::engine) struct Known {
    pub(super) head: Option<String>,
    pub(super) change: Option<Change>,
}

struct CatFile {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    autocrlf: bool,
    attributes: bool,
}

static CAT_FILES: LazyLock<Mutex<HashMap<PathBuf, CatFile>>> = LazyLock::new(Mutex::default);

impl Drop for CatFile {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl CatFile {
    #[expect(
        clippy::disallowed_methods,
        reason = "runs on a blocking engine thread, never the UI thread"
    )]
    fn spawn(root: &Path) -> io::Result<Self> {
        let config = super::git(
            root,
            &[
                "config",
                "--get-regexp",
                r"^core\.(autocrlf|attributesfile)$",
            ],
        )?;
        let config = String::from_utf8_lossy(&config.stdout).to_lowercase();
        let value = |key: &str| config.lines().find_map(|line| line.strip_prefix(key));
        let global = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                adeline_core::config::home()
                    .ok()
                    .map(|home| home.join(".config"))
            })
            .is_some_and(|config| config.join("git").join("attributes").exists());
        GIT_RUNS.with(|runs| runs.set(runs.get() + 1));
        let mut command = std::process::Command::new("git");
        command
            .args(["cat-file", "--batch"])
            .current_dir(root)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        };
        let mut child = command.spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other("git cat-file has no pipes"));
        };
        Ok(Self {
            child,
            input,
            output: BufReader::new(output),
            autocrlf: matches!(value("core.autocrlf "), Some("true" | "input")),
            attributes: global || value("core.attributesfile ").is_some(),
        })
    }

    fn blob(&mut self, spec: &str) -> io::Result<Option<Vec<u8>>> {
        writeln!(self.input, "{spec}")?;
        self.input.flush()?;
        let mut header = String::new();
        if self.output.read_line(&mut header)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut fields = header.trim_end().rsplitn(3, ' ');
        let (Some(size), Some(kind)) = (fields.next(), fields.next()) else {
            return Ok(None);
        };
        let Ok(size) = size.parse::<u64>() else {
            return Ok(None);
        };
        let mut contents = Vec::new();
        (&mut self.output)
            .take(size.min(LIMIT as u64 + 1))
            .read_to_end(&mut contents)?;
        let rest = size - contents.len() as u64 + 1;
        io::copy(&mut (&mut self.output).take(rest), &mut io::sink())?;
        Ok((kind == "blob").then_some(contents))
    }
}

fn with_cat_file<T>(
    root: &Path,
    read: impl FnOnce(&mut CatFile) -> io::Result<T>,
) -> io::Result<T> {
    let mut all = CAT_FILES.lock().unwrap_or_else(PoisonError::into_inner);
    let cat = match all.entry(root.to_path_buf()) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => entry.insert(CatFile::spawn(root)?),
    };
    let result = read(cat);
    if result.is_err() {
        all.remove(root);
    }
    result
}

pub(super) fn keep_only(roots: &HashSet<PathBuf>) {
    let mut all = CAT_FILES.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|root, _| roots.contains(root));
}

pub(super) fn restart(root: &Path) {
    let mut all = CAT_FILES.lock().unwrap_or_else(PoisonError::into_inner);
    all.remove(root);
}

fn attributes(root: &Path, path: &str) -> bool {
    let mut folder = root.to_path_buf();
    let mut found = root.join(".git").join("info").join("attributes").exists();
    for part in std::iter::once("").chain(adeline_docs::parent(path).split('/')) {
        folder.push(part);
        found |= folder.join(".gitattributes").exists();
    }
    found
}

/// Text as Git compares it: `autocrlf` turns CRLF into LF in a file Git sees
/// as text. `None` for anything else holding CR, a NUL or invalid UTF-8.
fn text(bytes: Vec<u8>, autocrlf: bool) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    if !text.contains('\r') {
        return Some(text);
    }
    let (mut printable, mut nonprintable, mut lone) = (0usize, 0usize, false);
    let bytes = text.as_bytes();
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'\r' => lone |= bytes.get(at + 1) != Some(&b'\n'),
            b'\n' => {}
            0x08 | b'\t' | 0x1b | 0x0c => printable += 1,
            0..32 | 127 => nonprintable += 1,
            _ => printable += 1,
        }
    }
    if bytes.last() == Some(&0x1a) {
        nonprintable = nonprintable.saturating_sub(1);
    }
    let binary = lone || (printable >> 7) < nonprintable;
    (autocrlf && !binary).then(|| text.replace("\r\n", "\n"))
}

fn patch(old_path: &str, new_path: &str, status: ChangeStatus, old: &str, new: &str) -> String {
    let deleted = status == ChangeStatus::Deleted;
    let mut patch = format!("diff --git a/{old_path} b/{new_path}\n");
    if deleted {
        patch.push_str("deleted file mode 100644\n");
    }
    if status == ChangeStatus::Renamed {
        let _ = write!(patch, "rename from {old_path}\nrename to {new_path}\n");
    }
    let target = if deleted {
        "/dev/null".to_owned()
    } else {
        format!("b/{new_path}")
    };
    let _ = write!(patch, "--- a/{old_path}\n+++ {target}\n");
    let range = |text: &str| match text.lines().count() {
        0 => "0,0".to_owned(),
        1 => "1".to_owned(),
        n => format!("1,{n}"),
    };
    let _ = writeln!(patch, "@@ -{} +{} @@", range(old), range(new));
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .timeout(Duration::from_millis(500))
        .diff_lines(old, new);
    for change in diff.iter_all_changes() {
        patch.push(match change.tag() {
            ChangeTag::Equal => ' ',
            ChangeTag::Delete => '-',
            ChangeTag::Insert => '+',
        });
        let line = change.value();
        patch.push_str(line);
        if !line.ends_with('\n') {
            patch.push_str("\n\\ No newline at end of file\n");
        }
    }
    patch
}

/// The file as `git diff` against `known.head` shows it, or `None` where only
/// Git can tell: attributes, links, binary content, CR line ends it would not
/// convert, or a change it shows without changing the text.
pub(super) fn read(root: &Path, path: &str, known: &Known) -> Option<ChangeFile> {
    let full = adeline_docs::resolve(root, path).ok()?;
    if std::fs::symlink_metadata(&full).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return None;
    }
    let worktree = || read_capped(&full).ok();
    let Some(change) = &known.change else {
        return Some(match worktree()? {
            None => too_large(),
            Some(bytes) if is_binary(&bytes) => binary(),
            Some(bytes) => ChangeFile {
                text: Some(adeline_docs::decode(bytes).0),
                ..ChangeFile::default()
            },
        });
    };
    if matches!(change.status, ChangeStatus::Untracked | ChangeStatus::Added) {
        return Some(match worktree()? {
            None => too_large(),
            Some(bytes) if is_binary(&bytes) => binary(),
            Some(bytes) => ChangeFile {
                patch: Some(added_patch(path, &String::from_utf8_lossy(&bytes))),
                ..ChangeFile::default()
            },
        });
    }
    let head = known.head.as_deref()?;
    let old = change.old_path.as_deref().unwrap_or(path);
    if old.contains('\n') || attributes(root, old) || attributes(root, path) {
        return None;
    }
    let new = if change.status == ChangeStatus::Deleted {
        Vec::new()
    } else {
        match worktree()? {
            None => return Some(too_large()),
            Some(bytes) => bytes,
        }
    };
    let (base, autocrlf) = with_cat_file(root, |cat| {
        if cat.attributes {
            return Ok(None);
        }
        Ok(cat
            .blob(&format!("{head}:{old}"))?
            .map(|blob| (blob, cat.autocrlf)))
    })
    .ok()??;
    if base.len() > LIMIT {
        return None;
    }
    let (old_text, new_text) = (text(base, false)?, text(new, autocrlf)?);
    if old_text == new_text {
        return None;
    }
    let patch = patch(old, path, change.status, &old_text, &new_text);
    Some(if patch.len() > LIMIT {
        too_large()
    } else {
        ChangeFile {
            patch: Some(patch),
            ..ChangeFile::default()
        }
    })
}
