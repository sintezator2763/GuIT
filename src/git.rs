use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

pub const DIFF_PREVIEW_BYTES: usize = 350_000;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub repositories: Vec<PathBuf>,
    pub active: Option<PathBuf>,
    pub repository_folder: Option<PathBuf>,
    pub name: String,
    pub email: String,
    pub github_token: String,
    pub light: bool,
    pub russian: bool,
    pub split_diff: bool,
    pub ignore_space: bool,
}

#[derive(Clone, Debug)]
pub struct Change {
    pub code: [u8; 2],
    pub path: PathBuf,
    pub original: Option<PathBuf>,
}

impl Change {
    pub fn staged(&self) -> bool {
        !matches!(self.code[0], b' ' | b'?' | b'!')
    }

    pub fn unstaged(&self) -> bool {
        self.code[1] != b' '
    }

    pub fn conflicted(&self) -> bool {
        matches!(
            &self.code,
            b"DD" | b"AU" | b"UD" | b"UA" | b"DU" | b"AA" | b"UU"
        )
    }
}

#[derive(Clone, Default)]
pub struct Commit {
    pub id: String,
    pub subject: String,
    pub author: String,
    pub date: String,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub branch: String,
    pub upstream: String,
    pub ahead: u32,
    pub behind: u32,
    pub has_head: bool,
    pub head_message: String,
    pub changes: Vec<Change>,
    pub commits: Vec<Commit>,
    pub branches: Vec<String>,
    pub remotes: Vec<String>,
    pub stashes: Vec<String>,
    pub tags: Vec<String>,
    pub worktrees: Vec<PathBuf>,
    pub operation: Option<&'static str>,
}

#[derive(Clone)]
pub struct Git {
    pub home: PathBuf,
    pub settings: Settings,
}

impl Git {
    pub fn load(root: &Path) -> Result<(Self, File)> {
        let home = root.join(".guit");
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&home)
            .map_err(err)?;
        let lock = OpenOptions::new()
            .mode(0o600)
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(home.join("instance.lock"))
            .map_err(err)?;
        lock.try_lock().map_err(|e| {
            trf!(
                "The GuIT directory is in use or inaccessible: {e}",
                "Папка GuIT уже используется или недоступна: {e}"
            )
        })?;
        for dir in [
            "config",
            "cache",
            "data",
            "state",
            "tmp",
            "ssh",
            "repositories",
        ] {
            fs::create_dir_all(home.join(dir)).map_err(err)?;
        }
        let settings = match fs::read(home.join("settings.json")) {
            Ok(raw) => serde_json::from_slice(&raw).map_err(err)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Settings::default(),
            Err(e) => return Err(err(e)),
        };
        Ok((Self { home, settings }, lock))
    }

    pub fn save(&self) -> Result<()> {
        let temp = self.home.join("settings.tmp");
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)
            .map_err(err)?;
        file.write_all(&serde_json::to_vec_pretty(&self.settings).map_err(err)?)
            .map_err(err)?;
        file.sync_all().map_err(err)?;
        fs::rename(temp, self.home.join("settings.json")).map_err(err)
    }

    pub fn absolute(&self, path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_owned()
        } else {
            self.home.join(path)
        }
    }

    pub fn store_path(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.home).unwrap_or(path).to_owned()
    }

    fn program(&self, name: &str) -> Command {
        let mut cmd = Command::new(name);
        cmd.env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .env("XDG_CACHE_HOME", self.home.join("cache"))
            .env("XDG_DATA_HOME", self.home.join("data"))
            .env("XDG_STATE_HOME", self.home.join("state"))
            .env("TMPDIR", self.home.join("tmp"))
            .env("LC_ALL", "C");
        cmd
    }

    fn command(&self, repo: &Path) -> Command {
        let mut cmd = self.program("git");
        for (key, _) in std::env::vars_os() {
            if key.as_bytes().starts_with(b"GIT_") {
                cmd.env_remove(key);
            }
        }
        let ssh_dir = self.home.join("ssh");
        let ssh = format!(
            "ssh -F /dev/null -o BatchMode=yes -o IdentityAgent=none -o IdentitiesOnly=yes -o StrictHostKeyChecking=accept-new -o GlobalKnownHostsFile=/dev/null -o UserKnownHostsFile={} -i {}",
            shell_quote(ssh_dir.join("known_hosts").as_os_str()),
            shell_quote(ssh_dir.join("id_ed25519").as_os_str()),
        );
        cmd.current_dir(repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.home.join("config/gitconfig"))
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .env("GIT_PAGER", "cat")
            .env("GIT_EDITOR", "true")
            .env("GIT_SSH_COMMAND", ssh)
            .args([
                "-c",
                "core.quotepath=false",
                "-c",
                "color.ui=false",
                "-c",
                "credential.helper=",
                "-c",
                "core.askPass=",
            ]);
        if !self.settings.name.is_empty() {
            cmd.args(["-c", &format!("user.name={}", self.settings.name)]);
        }
        if !self.settings.email.is_empty() {
            cmd.args(["-c", &format!("user.email={}", self.settings.email)]);
        }
        if !self.settings.github_token.is_empty() {
            cmd.env("GUIT_GITHUB_TOKEN", &self.settings.github_token)
                .args(["-c", "credential.https://github.com.helper=!f() { if test \"$1\" = get; then printf 'username=x-access-token\\npassword=%s\\n' \"$GUIT_GITHUB_TOKEN\"; fi; }; f"]);
        }
        cmd
    }

    pub fn run<I, S>(&self, repo: &Path, args: I) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        output(self.command(repo).args(args).output().map_err(err)?)
    }

    pub fn run_preview<I, S>(&self, repo: &Path, args: I) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        output(preview_output(self.command(repo).args(args))?)
    }

    pub fn text(&self, repo: &Path, args: &[&str]) -> Result<String> {
        self.run(repo, args)
            .map(|raw| String::from_utf8_lossy(&raw).into_owned())
    }

    pub fn repo_root(&self, folder: &Path) -> Result<PathBuf> {
        let mut bytes = self.run(folder, ["rev-parse", "--show-toplevel"])?;
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
        }
        Ok(PathBuf::from(OsString::from_vec(bytes)))
    }

    pub fn has_head(&self, repo: &Path) -> Result<bool> {
        let result = self
            .command(repo)
            .args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
            .output()
            .map_err(err)?;
        if result.status.code() == Some(1) && result.stderr.is_empty() {
            return Ok(false);
        }
        output(result).map(|_| true)
    }

    pub fn snapshot(&self, repo: &Path) -> Result<Snapshot> {
        let status = self.run(
            repo,
            [
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--no-renames",
            ],
        )?;
        let has_head = self.has_head(repo)?;
        let branch = self
            .text(repo, &["symbolic-ref", "--short", "-q", "HEAD"])
            .or_else(|_| self.text(repo, &["rev-parse", "--short", "HEAD"]))?;
        let upstream = self
            .text(
                repo,
                &[
                    "rev-parse",
                    "--abbrev-ref",
                    "--symbolic-full-name",
                    "@{upstream}",
                ],
            )
            .unwrap_or_default();
        let mut counts = self
            .text(
                repo,
                &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
            )
            .unwrap_or_default()
            .split_whitespace()
            .map(|field| field.parse().unwrap_or(0))
            .collect::<Vec<_>>()
            .into_iter();
        let commits = if has_head {
            self.text(
                repo,
                &["log", "-n", "300", "--format=%H%x00%s%x00%an%x00%as%x00"],
            )?
            .split('\0')
            .collect::<Vec<_>>()
            .chunks_exact(4)
            .map(|fields| Commit {
                id: fields[0].trim().to_owned(),
                subject: fields[1].to_owned(),
                author: fields[2].to_owned(),
                date: fields[3].to_owned(),
            })
            .collect()
        } else {
            Vec::new()
        };
        let operation = [
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
        ]
        .into_iter()
        .find_map(|(file, operation)| {
            let mut raw = self.run(repo, ["rev-parse", "--git-path", file]).ok()?;
            if raw.last() == Some(&b'\n') {
                raw.pop();
            }
            repo.join(PathBuf::from(OsString::from_vec(raw)))
                .exists()
                .then_some(operation)
        });
        Ok(Snapshot {
            branch: branch.trim().to_owned(),
            upstream: upstream.trim().to_owned(),
            ahead: counts.next().unwrap_or(0),
            behind: counts.next().unwrap_or(0),
            has_head,
            head_message: if has_head {
                self.text(repo, &["log", "-1", "--format=%B"])?
            } else {
                String::new()
            },
            changes: parse_status(&status),
            commits,
            operation,
            branches: lines(self.text(
                repo,
                &[
                    "for-each-ref",
                    "--format=%(refname)",
                    "refs/heads",
                    "refs/remotes",
                ],
            )?),
            remotes: lines(self.text(repo, &["remote"])?),
            stashes: lines(self.text(repo, &["stash", "list"])?),
            tags: lines(self.text(repo, &["tag", "--list"])?),
            worktrees: self
                .run(repo, ["worktree", "list", "--porcelain", "-z"])?
                .split(|&b| b == 0)
                .filter_map(|field| field.strip_prefix(b"worktree "))
                .map(|path| PathBuf::from(OsStr::from_bytes(path)))
                .collect(),
        })
    }

    pub fn diff(&self, repo: &Path, change: &Change, staged: bool) -> Result<Vec<u8>> {
        let mut args = vec![
            os("diff"),
            os("--no-ext-diff"),
            os("--no-textconv"),
            os("--no-color"),
            os("--no-renames"),
            os("--no-relative"),
            os("--src-prefix=a/"),
            os("--dst-prefix=b/"),
        ];
        if staged {
            args.push(os("--cached"));
        }
        if self.settings.ignore_space {
            args.push(os("--ignore-all-space"));
        }
        let untracked = change.code == *b"??";
        if untracked {
            args.extend([
                os("--no-index"),
                os("--"),
                os("/dev/null"),
                change.path.as_os_str(),
            ]);
            let result = preview_output(self.command(repo).args(args))?;
            if result.status.code() == Some(1) {
                return Ok(result.stdout);
            }
            return output(result);
        }
        args.extend([os("--"), change.path.as_os_str()]);
        if let Some(original) = &change.original {
            args.push(original.as_os_str());
        }
        self.run_preview(repo, args)
    }

    pub fn files_in_commit(&self, repo: &Path, id: &str) -> Result<Vec<PathBuf>> {
        Ok(self
            .run(
                repo,
                [
                    "diff-tree",
                    "--root",
                    "--first-parent",
                    "-r",
                    "--no-commit-id",
                    "--name-only",
                    "-z",
                    "--no-renames",
                    id,
                    "--",
                ],
            )?
            .split(|&b| b == 0)
            .filter(|entry| !entry.is_empty())
            .map(|entry| PathBuf::from(OsStr::from_bytes(entry)))
            .collect())
    }

    pub fn commit_diff(&self, repo: &Path, id: &str, path: Option<&Path>) -> Result<Vec<u8>> {
        let mut args = vec![
            os("show"),
            os("--format=fuller"),
            os("--first-parent"),
            os("--diff-merges=first-parent"),
            os("--no-ext-diff"),
            os("--no-textconv"),
            os(id),
            os("--"),
        ];
        if self.settings.ignore_space {
            args.insert(1, os("--ignore-all-space"));
        }
        if let Some(path) = path {
            args.push(path.as_os_str());
        }
        self.run_preview(repo, args)
    }

    pub fn stage(
        &self,
        repo: &Path,
        paths: &[PathBuf],
        include: bool,
        has_head: bool,
    ) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut args = if include {
            vec!["add", "-A", "--"]
        } else if has_head {
            vec!["restore", "--staged", "--"]
        } else {
            vec!["rm", "--cached", "-r", "--"]
        };
        self.run(
            repo,
            args.drain(..)
                .map(os)
                .chain(paths.iter().map(|path| path.as_os_str())),
        )?;
        Ok(())
    }

    pub fn apply_hunk(&self, repo: &Path, patch: &[u8], reverse: bool) -> Result<()> {
        let mut cmd = self.command(repo);
        cmd.args(["apply", "--cached", "--whitespace=nowarn", "--recount"]);
        if reverse {
            cmd.arg("--reverse");
        }
        pipe(&mut cmd, patch)?;
        Ok(())
    }

    pub fn edit_history(
        &self,
        repo: &Path,
        base: &str,
        plan: &str,
        message: &str,
    ) -> Result<Vec<u8>> {
        let executable = std::env::current_exe().map_err(err)?;
        let quoted = shell_quote(executable.as_os_str());
        let mut cmd = self.command(repo);
        cmd.env("GIT_SEQUENCE_EDITOR", format!("{quoted} --sequence-editor"))
            .env("GUIT_REBASE_PLAN", plan);
        if !message.trim().is_empty() {
            cmd.env("GIT_EDITOR", format!("{quoted} --message-editor"))
                .env("GUIT_REBASE_MESSAGE", message);
        }
        cmd.args(["rebase", "-i", "--no-autosquash", "--no-rebase-merges"]);
        if base.is_empty() {
            cmd.arg("--root");
        } else {
            cmd.arg(base);
        }
        output(cmd.output().map_err(err)?)
    }

    pub fn github(
        &self,
        method: &str,
        endpoint: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value> {
        let token = &self.settings.github_token;
        if token.is_empty()
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(tr!(
                "Add a valid GitHub token in GuIT Settings.",
                "Добавьте действующий GitHub-токен в настройках GuIT."
            )
            .into());
        }
        let mut config = format!("header = \"Authorization: Bearer {token}\"\n");
        if let Some(body) = body {
            let escaped = body.to_string().replace('\\', "\\\\").replace('"', "\\\"");
            config.push_str(&format!("data-binary = \"{escaped}\"\n"));
        }
        let mut cmd = self.program("curl");
        cmd.args([
            "-q",
            "--silent",
            "--show-error",
            "--max-time",
            "35",
            "--config",
            "-",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "Content-Type: application/json",
            "-w",
            "\n%{http_code}",
            "-X",
            method,
            &format!("https://api.github.com{endpoint}"),
        ]);
        let raw = String::from_utf8_lossy(&pipe(&mut cmd, config.as_bytes())?).into_owned();
        let (body, status) = raw
            .rsplit_once('\n')
            .ok_or(tr!("Empty response from GitHub", "Пустой ответ GitHub"))?;
        let value: serde_json::Value = serde_json::from_str(body).map_err(err)?;
        if status.starts_with('2') {
            Ok(value)
        } else {
            Err(format!(
                "GitHub HTTP {status}: {}",
                value["message"]
                    .as_str()
                    .unwrap_or(tr!("request failed", "ошибка запроса"))
            ))
        }
    }
}

pub fn github_slug(remote: &str) -> Option<String> {
    let path = remote
        .trim()
        .strip_prefix("https://github.com/")
        .or_else(|| remote.trim().strip_prefix("git@github.com:"))
        .or_else(|| remote.trim().strip_prefix("ssh://git@github.com/"))?;
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    let (owner, repo) = path.split_once('/')?;
    [owner, repo]
        .into_iter()
        .all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
        .then(|| path.to_owned())
}

pub fn hunk_patches(raw: &[u8]) -> Vec<Vec<u8>> {
    let mut offset = 0;
    let mut starts = Vec::new();
    for line in raw.split_inclusive(|&byte| byte == b'\n') {
        if line.starts_with(b"@@ ") {
            starts.push(offset);
        }
        offset += line.len();
    }
    let Some(&first) = starts.first() else {
        return Vec::new();
    };
    let header = &raw[..first];
    if [
        b"new file mode".as_slice(),
        b"deleted file mode",
        b"old mode",
        b"rename ",
        b"Subproject commit",
    ]
    .iter()
    .any(|marker| {
        raw.split(|&b| b == b'\n')
            .any(|line| line.starts_with(marker))
    }) {
        return Vec::new();
    }
    starts.push(raw.len());
    starts
        .windows(2)
        .map(|range| [header, &raw[range[0]..range[1]]].concat())
        .collect()
}

pub fn select_patch_line(patch: &[u8], index: usize, reverse: bool) -> Option<Vec<u8>> {
    let mut result = Vec::new();
    let mut row = None;
    let mut kept = true;
    let mut selected = false;
    let drop = if reverse { b'-' } else { b'+' };
    let context = if reverse { b'+' } else { b'-' };
    for line in patch.split_inclusive(|&byte| byte == b'\n') {
        let Some(number) = row else {
            result.extend(line);
            if line.starts_with(b"@@ ") {
                row = Some(0);
            }
            continue;
        };
        row = Some(number + 1);
        let prefix = *line.first()?;
        match (prefix, number == index) {
            (b'+' | b'-', true) => {
                result.extend(line);
                kept = true;
                selected = true;
            }
            (prefix, false) if prefix == drop => kept = false,
            (prefix, false) if prefix == context => {
                result.push(b' ');
                result.extend(&line[1..]);
                kept = true;
            }
            (b'\\', _) if !kept => {}
            _ => {
                result.extend(line);
                kept = true;
            }
        }
    }
    selected.then_some(result)
}

fn parse_status(raw: &[u8]) -> Vec<Change> {
    let mut fields = raw.split(|&b| b == 0);
    let mut changes = Vec::new();
    while let Some(field) = fields.next() {
        if field.len() < 4 {
            continue;
        }
        let code = [field[0], field[1]];
        let path = PathBuf::from(OsStr::from_bytes(&field[3..]));
        let original = code
            .iter()
            .any(|b| matches!(b, b'R' | b'C'))
            .then(|| {
                fields
                    .next()
                    .map(|path| PathBuf::from(OsStr::from_bytes(path)))
            })
            .flatten();
        changes.push(Change {
            code,
            path,
            original,
        });
    }
    changes
}

fn preview_output(cmd: &mut Command) -> Result<Output> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(err)?;
    let mut stdout = child.stdout.take().ok_or(tr!(
        "Could not open Git output",
        "Не удалось открыть вывод Git"
    ))?;
    std::thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let mut preview = Vec::new();
            (&mut stdout)
                .take((DIFF_PREVIEW_BYTES + 1) as u64)
                .read_to_end(&mut preview)?;
            io::copy(&mut stdout, &mut io::sink())?;
            Ok::<_, io::Error>(preview)
        });
        let mut result = child.wait_with_output().map_err(err)?;
        result.stdout = reader
            .join()
            .map_err(|_| {
                tr!(
                    "Could not read Git output",
                    "Не удалось прочитать вывод Git"
                )
            })?
            .map_err(err)?;
        Ok(result)
    })
}

fn pipe(cmd: &mut Command, input: &[u8]) -> Result<Vec<u8>> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(err)?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or(tr!("Could not open stdin", "Не удалось открыть stdin"))?;
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || stdin.write_all(input));
        let result = output(child.wait_with_output().map_err(err)?);
        if result.is_ok() {
            writer
                .join()
                .map_err(|_| tr!("Could not write to stdin", "Ошибка записи в stdin"))?
                .map_err(err)?;
        }
        result
    })
}

fn output(output: Output) -> Result<Vec<u8>> {
    if output.status.success() {
        return Ok(output.stdout);
    }
    let message = String::from_utf8_lossy(&output.stderr);
    if message.trim().is_empty() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if stdout.trim().is_empty() {
            return Err(trf!("Exit status: {}", "Код завершения: {}", output.status));
        }
        return Err(stdout.trim().to_owned());
    }
    Err(message.trim().to_owned())
}

fn lines(text: String) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}
pub fn os(value: &str) -> &OsStr {
    OsStr::new(value)
}
pub fn err(value: impl std::fmt::Display) -> String {
    value.to_string()
}

fn shell_quote(path: &OsStr) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests;
