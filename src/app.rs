mod actions;

use crate::diff::Diff;
use crate::git::{self, Change, Git, Result, Snapshot};
use eframe::egui::{self, Color32, RichText, Ui};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Changes,
    History,
    Stashes,
    Pulls,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormKind {
    Open,
    Init,
    Clone,
    Branch,
    RenameBranch,
    Merge,
    Rebase,
    Remote,
    Tag,
    Stash,
    Worktree,
    Submodule,
    Publish,
    PullRequest,
    Settings,
    FetchPr,
    GitHubClone,
}

impl FormKind {
    fn title(self) -> &'static str {
        match self {
            Self::Open => tr!("Open repository", "Открыть репозиторий"),
            Self::Init => tr!("Create repository", "Создать репозиторий"),
            Self::Clone => tr!("Clone repository", "Клонировать репозиторий"),
            Self::Branch => tr!("New branch", "Новая ветка"),
            Self::RenameBranch => tr!("Rename branch", "Переименовать ветку"),
            Self::Merge => tr!("Merge branches", "Слияние веток"),
            Self::Rebase => tr!("Rebase branch", "Перебазировать ветку"),
            Self::Remote => tr!("Add or edit remote", "Добавить или изменить remote"),
            Self::Tag => tr!("Create tag", "Создать тег"),
            Self::Stash => tr!("Stash changes", "Сохранить в stash"),
            Self::Worktree => tr!("Create worktree", "Создать рабочее дерево"),
            Self::Submodule => tr!("Add submodule", "Добавить подмодуль"),
            Self::Publish => tr!("Publish to GitHub", "Опубликовать на GitHub"),
            Self::PullRequest => tr!("Create pull request", "Создать pull request"),
            Self::Settings => tr!("GuIT Settings", "Настройки GuIT"),
            Self::FetchPr => tr!("Fetch pull request branch", "Скачать ветку pull request"),
            Self::GitHubClone => tr!("GitHub repositories", "Репозитории GitHub"),
        }
    }
}

struct Form {
    kind: FormKind,
    a: String,
    b: String,
    c: String,
    flag: bool,
    folder: String,
    existing_folder: bool,
    existing_path: String,
    remember_folder: bool,
}

enum Outcome {
    Message(String),
    FolderPicked(Option<String>),
    RepositoryCreated {
        root: PathBuf,
        default_folder: Option<PathBuf>,
        message: String,
    },
    Opened(PathBuf),
    Rewrite(Rewrite),
    Clipboard(String),
    Browser(String),
    Committed,
    AuthorIdentityRequired,
    Pulls(Vec<Pull>),
    GitHubRepos(Vec<(String, String)>),
}

struct Pull {
    number: u64,
    title: String,
    by: String,
    url: String,
    state: String,
}

struct Job {
    label: String,
    result: Receiver<Result<Outcome>>,
    close_form_on_success: bool,
}

enum ReadKind {
    Snapshot,
    Changes(Change, bool),
    History(String, Option<PathBuf>),
    Stash(usize),
}

enum ReadResult {
    Snapshot(Box<Snapshot>),
    Diff(Diff, Vec<PathBuf>),
}

struct ReadJob {
    result: Receiver<Result<ReadResult>>,
    snapshot: bool,
    repository_epoch: u64,
    selection_epoch: u64,
}

struct Confirmation {
    title: String,
    body: String,
    job: Option<Box<dyn FnOnce(&Git, &Path) -> Result<Outcome> + Send>>,
}

struct Rewrite {
    source: String,
    base: String,
    commits: Vec<git::Commit>,
    squash: bool,
    message: String,
}

pub struct App {
    git: Git,
    _lock: File,
    repo: Option<PathBuf>,
    snapshot: Snapshot,
    refreshed: Instant,
    refresh_pending: bool,
    diff_pending: Option<ReadKind>,
    reader: Option<ReadJob>,
    repository_epoch: u64,
    selection_epoch: u64,
    tab: Tab,
    change: Option<PathBuf>,
    staged_diff: bool,
    history: usize,
    history_file: Option<PathBuf>,
    history_files: Vec<PathBuf>,
    stash: usize,
    pulls: Vec<Pull>,
    github_repos: Vec<(String, String)>,
    diff: Option<Diff>,
    diff_error: Option<String>,
    search: String,
    filter: String,
    summary: String,
    description: String,
    coauthor: String,
    amend: bool,
    form: Option<Form>,
    confirm: Option<Confirmation>,
    rewrite: Option<Rewrite>,
    job: Option<Job>,
    status: String,
    error: Option<String>,
    diff_scroll: u64,
}

impl App {
    pub fn new(git: Git, lock: File, initial: Option<PathBuf>) -> Self {
        let previous = git.settings.active.as_ref().map(|path| git.absolute(path));
        let mut this = Self {
            git,
            _lock: lock,
            repo: None,
            snapshot: Snapshot::default(),
            refreshed: Instant::now(),
            refresh_pending: false,
            diff_pending: None,
            reader: None,
            repository_epoch: 0,
            selection_epoch: 0,
            tab: Tab::Changes,
            change: None,
            staged_diff: false,
            history: 0,
            history_file: None,
            history_files: Vec::new(),
            stash: 0,
            pulls: Vec::new(),
            github_repos: Vec::new(),
            diff: None,
            diff_error: None,
            search: String::new(),
            filter: String::new(),
            summary: String::new(),
            description: String::new(),
            coauthor: String::new(),
            amend: false,
            form: None,
            confirm: None,
            rewrite: None,
            job: None,
            status: String::new(),
            error: None,
            diff_scroll: 0,
        };
        if let Some(path) = initial.or(previous) {
            this.open(&path);
        }
        this
    }

    fn open(&mut self, path: &Path) {
        let path = path.to_owned();
        self.start(
            tr!("Opening repository", "Открытие репозитория"),
            move |git, _| {
                let path = path.canonicalize().map_err(git::err)?;
                Ok(Outcome::Opened(git.repo_root(&path)?))
            },
        );
    }

    fn set_repository(&mut self, root: PathBuf) {
        let key = self.git.store_path(&root);
        if !self.git.settings.repositories.contains(&key) {
            self.git.settings.repositories.push(key.clone());
        }
        self.git.settings.active = Some(key);
        self.repo = Some(root);
        self.snapshot = Snapshot::default();
        self.change = None;
        self.history = 0;
        self.history_file = None;
        self.history_files.clear();
        self.stash = 0;
        self.pulls.clear();
        self.filter.clear();
        self.summary.clear();
        self.description.clear();
        self.coauthor.clear();
        self.amend = false;
        self.error = None;
        self.status.clear();
        self.tab = Tab::Changes;
        self.load_diff(true);
        self.save();
    }

    fn save(&mut self) {
        if let Err(error) = self.git.save() {
            self.error = Some(error);
        }
    }

    fn refresh(&mut self) {
        if self.repo.is_some() {
            self.refresh_pending = true;
        }
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        let previous_id = self
            .snapshot
            .commits
            .get(self.history)
            .map(|commit| &commit.id);
        self.history = previous_id
            .and_then(|id| snapshot.commits.iter().position(|commit| &commit.id == id))
            .unwrap_or(0);
        if !snapshot
            .changes
            .iter()
            .any(|change| Some(&change.path) == self.change.as_ref())
        {
            self.change = snapshot.changes.first().map(|change| change.path.clone());
            self.staged_diff = snapshot
                .changes
                .first()
                .is_some_and(|change| !change.unstaged());
        }
        if let Some(change) = snapshot
            .changes
            .iter()
            .find(|change| Some(&change.path) == self.change.as_ref())
        {
            if self.staged_diff && !change.staged() {
                self.staged_diff = false;
            }
            if !self.staged_diff && !change.unstaged() {
                self.staged_diff = true;
            }
        }
        self.stash = self.stash.min(snapshot.stashes.len().saturating_sub(1));
        self.snapshot = snapshot;
        self.load_diff(false);
    }

    fn load_diff(&mut self, reset_scroll: bool) {
        self.selection_epoch = self.selection_epoch.wrapping_add(1);
        if reset_scroll {
            self.diff_scroll = self.diff_scroll.wrapping_add(1);
            self.diff = None;
        }
        self.diff_error = None;
        self.diff_pending = match self.tab {
            Tab::Changes => self
                .snapshot
                .changes
                .iter()
                .find(|item| Some(&item.path) == self.change.as_ref())
                .map(|change| ReadKind::Changes(change.clone(), self.staged_diff)),
            Tab::History => self
                .snapshot
                .commits
                .get(self.history)
                .map(|commit| ReadKind::History(commit.id.clone(), self.history_file.clone())),
            Tab::Stashes if !self.snapshot.stashes.is_empty() => Some(ReadKind::Stash(self.stash)),
            _ => None,
        };
        if self.diff_pending.is_none() {
            self.diff = None;
            self.history_files.clear();
        }
    }

    fn poll_reader(&mut self) {
        if let Some(read) = &self.reader {
            let result = match read.result.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err(tr!(
                    "Could not read the Git result.",
                    "Не удалось получить результат чтения Git."
                )
                .into()),
            };
            let current_repo =
                self.repository_epoch == read.repository_epoch && self.repo.is_some();
            let current_selection = self.selection_epoch == read.selection_epoch;
            if current_repo {
                match result {
                    Ok(ReadResult::Snapshot(snapshot)) => self.apply_snapshot(*snapshot),
                    Ok(ReadResult::Diff(diff, files)) if current_selection => {
                        self.diff = Some(diff);
                        self.history_files = files;
                        if self
                            .history_file
                            .as_ref()
                            .is_some_and(|file| !self.history_files.contains(file))
                        {
                            self.history_file = None;
                        }
                    }
                    Err(error) if read.snapshot => self.error = Some(error),
                    Err(error) if current_selection => self.diff_error = Some(error),
                    _ => {}
                }
            }
            self.reader = None;
        }
        if self.job.is_some() {
            return;
        }
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let request = if self.refresh_pending {
            self.refresh_pending = false;
            self.refreshed = Instant::now();
            ReadKind::Snapshot
        } else {
            let Some(request) = self.diff_pending.take() else {
                return;
            };
            request
        };
        let snapshot = matches!(request, ReadKind::Snapshot);
        let git = self.git.clone();
        let (sender, result) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(read_git(&git, &repo, request));
        });
        self.reader = Some(ReadJob {
            result,
            snapshot,
            repository_epoch: self.repository_epoch,
            selection_epoch: self.selection_epoch,
        });
    }

    fn switch_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.filter.clear();
            self.load_diff(true);
            if tab == Tab::Pulls && self.pulls.is_empty() {
                self.load_pulls();
            }
        }
    }

    fn start<F>(&mut self, label: impl Into<String>, task: F)
    where
        F: FnOnce(&Git, &Path) -> Result<Outcome> + Send + 'static,
    {
        if self.job.is_some() {
            return;
        }
        let label = label.into();
        let git = self.git.clone();
        let repo = self.repo.clone().unwrap_or_else(|| git.home.clone());
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(task(&git, &repo));
        });
        self.repository_epoch = self.repository_epoch.wrapping_add(1);
        self.job = Some(Job {
            label,
            result: receiver,
            close_form_on_success: false,
        });
        self.error = None;
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else {
            return;
        };
        let result = match job.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(tr!(
                "The operation finished without a result.",
                "Операция завершилась без результата."
            )
            .into()),
        };
        if result.is_ok() && job.close_form_on_success {
            self.form = None;
        }
        self.job = None;
        match result {
            Ok(Outcome::Message(message)) => self.status = message,
            Ok(Outcome::FolderPicked(path)) => {
                if let (Some(form), Some(path)) = (&mut self.form, path) {
                    if form.kind == FormKind::Open {
                        form.a = path;
                    } else if form.existing_folder {
                        form.existing_path = path;
                    } else {
                        form.folder = path;
                    }
                }
            }
            Ok(Outcome::RepositoryCreated {
                root,
                default_folder,
                message,
            }) => {
                if let Some(folder) = default_folder {
                    self.git.settings.repository_folder = Some(self.git.store_path(&folder));
                }
                self.set_repository(root);
                self.status = message;
            }
            Ok(Outcome::Opened(root)) => self.set_repository(root),
            Ok(Outcome::Rewrite(rewrite)) => self.rewrite = Some(rewrite),
            Ok(Outcome::Clipboard(text)) => ctx.copy_text(text),
            Ok(Outcome::Browser(url)) => self.launch(git::os(&url)),
            Ok(Outcome::AuthorIdentityRequired) => {
                self.form(FormKind::Settings);
                self.status = tr!(
                    "Enter your Git author name and email, save, then retry the commit.",
                    "Укажите имя и email автора Git, сохраните настройки и повторите коммит."
                )
                .into();
            }
            Ok(Outcome::Committed) => {
                self.summary.clear();
                self.description.clear();
                self.coauthor.clear();
                self.amend = false;
                self.status = tr!("Commit saved", "Коммит сохранён").into();
            }
            Ok(Outcome::Pulls(pulls)) => self.pulls = pulls,
            Ok(Outcome::GitHubRepos(repos)) => self.github_repos = repos,
            Err(error) => self.error = Some(error),
        }
        self.refresh();
    }

    fn command(&mut self, label: &'static str, args: Vec<String>) {
        self.start(label, move |git, repo| {
            let result = git.run(repo, args)?;
            Ok(command_message(result, label))
        });
    }

    fn simple(&mut self, label: &'static str, args: &[&str]) {
        self.command(label, args.iter().map(|s| (*s).into()).collect());
    }

    fn ask<F>(&mut self, title: &str, body: impl Into<String>, task: F)
    where
        F: FnOnce(&Git, &Path) -> Result<Outcome> + Send + 'static,
    {
        self.confirm = Some(Confirmation {
            title: title.into(),
            body: body.into(),
            job: Some(Box::new(task)),
        });
    }

    fn ask_command(&mut self, title: &'static str, body: impl Into<String>, args: Vec<String>) {
        self.ask(title, body, move |git, repo| {
            Ok(command_message(git.run(repo, args)?, title))
        });
    }

    fn repo_name(&self) -> String {
        self.repo
            .as_deref()
            .map(file_name)
            .unwrap_or_else(|| tr!("Choose a repository", "Выбрать репозиторий").into())
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let busy = self.job.is_some();
        ui.horizontal(|ui| {
            ui.label(RichText::new("GuIT").size(22.0).strong());
            ui.add_space(13.0);
            ui.add_enabled_ui(!busy, |ui| {
                ui.menu_button(tr!("Repository", "Репозиторий"), |ui| {
                    self.repository_menu(ui)
                });
                ui.add_enabled_ui(self.repo.is_some(), |ui| {
                    ui.menu_button(tr!("Branch", "Ветка"), |ui| self.branch_menu(ui));
                    ui.menu_button("GitHub", |ui| self.github_menu(ui));
                });
                ui.menu_button(tr!("View", "Вид"), |ui| {
                    if ui
                        .checkbox(
                            &mut self.git.settings.light,
                            tr!("Light theme", "Светлая тема"),
                        )
                        .changed()
                    {
                        style(ui.ctx(), self.git.settings.light);
                        self.save();
                    }
                    if ui
                        .checkbox(
                            &mut self.git.settings.split_diff,
                            tr!("Split diff", "Две колонки diff"),
                        )
                        .changed()
                    {
                        self.save();
                    }
                    if ui
                        .checkbox(
                            &mut self.git.settings.ignore_space,
                            tr!("Ignore whitespace", "Игнорировать пробелы"),
                        )
                        .changed()
                    {
                        self.save();
                        self.load_diff(false);
                    }
                    if menu(ui, tr!("Settings…", "Настройки…")) {
                        self.form(FormKind::Settings);
                    }
                });
            });
        });
        ui.separator();
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                ui.menu_button(RichText::new(self.repo_name()).strong(), |ui| {
                    self.repo_picker(ui)
                });
                ui.add_enabled_ui(self.repo.is_some(), |ui| {
                    ui.separator();
                    let branch = &self.snapshot.branch;
                    let branch_label = if branch.is_empty() {
                        tr!("Branch", "Ветка").to_owned()
                    } else {
                        trf!("Branch  {branch}", "Ветка  {branch}")
                    };
                    ui.menu_button(branch_label, |ui| self.branch_picker(ui));
                    ui.separator();
                    if ui
                        .button("Fetch")
                        .on_hover_text(tr!(
                            "Fetch updated refs from all remotes",
                            "Обновить ссылки со всех remote"
                        ))
                        .clicked()
                    {
                        self.simple("Fetch", &["fetch", "--all", "--prune"]);
                    }
                    let pull = if self.snapshot.behind > 0 {
                        format!("Pull · {}", self.snapshot.behind)
                    } else {
                        "Pull".into()
                    };
                    if ui.button(pull).clicked() {
                        self.simple("Pull", &["pull", "--ff-only"]);
                    }
                    if ui
                        .button(if self.snapshot.upstream.is_empty() {
                            tr!("Publish branch", "Опубликовать ветку").into()
                        } else if self.snapshot.ahead > 0 {
                            format!("Push · {}", self.snapshot.ahead)
                        } else {
                            "Push".into()
                        })
                        .clicked()
                    {
                        self.push();
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(tr!("Settings", "Настройки"))
                        .on_hover_text(tr!("Settings", "Настройки"))
                        .clicked()
                    {
                        self.form(FormKind::Settings);
                    }
                    if ui
                        .button(tr!("Refresh", "Обновить"))
                        .on_hover_text(tr!("Refresh local status", "Обновить локальный статус"))
                        .clicked()
                    {
                        self.refresh();
                    }
                });
            });
        });
    }

    fn workspace_sidebar(&mut self, ui: &mut Ui) {
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            ui.horizontal(|ui| {
                for (tab, text) in [
                    (Tab::Changes, tr!("Changes", "Изменения")),
                    (Tab::History, tr!("History", "История")),
                    (Tab::Stashes, "Stash"),
                ] {
                    if ui.selectable_label(self.tab == tab, text).clicked() {
                        self.switch_tab(tab);
                    }
                }
                if ui.selectable_label(self.tab == Tab::Pulls, "PR").clicked() {
                    self.switch_tab(Tab::Pulls);
                }
            });
            ui.separator();
            match self.tab {
                Tab::Changes => self.changes_sidebar(ui),
                Tab::History => self.history_sidebar(ui),
                Tab::Stashes => self.stash_sidebar(ui),
                Tab::Pulls => self.pulls_sidebar(ui),
            }
        });
    }

    fn changes_sidebar(&mut self, ui: &mut Ui) {
        let all: Vec<_> = self
            .snapshot
            .changes
            .iter()
            .filter(|change| !change.conflicted())
            .cloned()
            .collect();
        let all_staged = !all.is_empty()
            && all
                .iter()
                .all(|change| change.staged() && !change.unstaged());
        let mut checked = all_staged;
        ui.horizontal(|ui| {
            if ui
                .checkbox(
                    &mut checked,
                    trf!("Files: {}", "Файлы · {}", self.snapshot.changes.len()),
                )
                .changed()
            {
                let paths = all
                    .into_iter()
                    .filter(|change| checked || change.staged())
                    .map(|change| change.path)
                    .collect();
                self.stage_paths(paths, checked);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                muted(
                    ui,
                    trf!(
                        "{} staged",
                        "{} в индексе",
                        self.snapshot.changes.iter().filter(|c| c.staged()).count()
                    ),
                );
            });
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text(tr!("Filter files", "Фильтр файлов"))
                .desired_width(f32::INFINITY),
        );
        let height = (ui.available_height()
            - if self.snapshot.operation.is_some() {
                260.0
            } else {
                216.0
            })
        .max(50.0);
        let mut action = None;
        egui::ScrollArea::vertical()
            .id_salt("changes")
            .auto_shrink([false, false])
            .max_height(height)
            .show(ui, |ui| {
                for change in &self.snapshot.changes {
                    let path = change.path.to_string_lossy();
                    if !path.to_lowercase().contains(&self.filter.to_lowercase()) {
                        continue;
                    }
                    let selected = Some(&change.path) == self.change.as_ref();
                    ui.horizontal(|ui| {
                        let mut staged = change.staged();
                        if ui
                            .add_enabled(
                                !change.conflicted(),
                                egui::Checkbox::without_text(&mut staged),
                            )
                            .changed()
                        {
                            action =
                                Some((change.clone(), if staged { "stage" } else { "unstage" }));
                        }
                        let code = if change.conflicted() {
                            "!"
                        } else if change.code == *b"??" {
                            "+"
                        } else if change.code.contains(&b'D') {
                            "-"
                        } else if change.code.contains(&b'A') {
                            "+"
                        } else {
                            "~"
                        };
                        ui.label(RichText::new(code).monospace().color(accent(ui)));
                        let label = egui::Button::new(path.as_ref())
                            .selected(selected)
                            .truncate();
                        let response = ui
                            .add_sized([ui.available_width(), 26.0], label)
                            .on_hover_text(path.as_ref());
                        if response.clicked() && !selected {
                            self.change = Some(change.path.clone());
                            self.staged_diff = !change.unstaged();
                        }
                        response.context_menu(|ui| {
                            if menu(ui, tr!("Copy path", "Копировать путь")) {
                                ui.ctx().copy_text(path.into_owned());
                            }
                            if change.unstaged()
                                && !change.conflicted()
                                && menu(ui, tr!("Stage entire file", "Добавить весь файл в индекс"))
                            {
                                action = Some((change.clone(), "stage"));
                            }
                            if menu(ui, tr!("Open file", "Открыть файл")) {
                                action = Some((change.clone(), "open"));
                            }
                            if change.conflicted() {
                                if menu(ui, tr!("Use ours", "Взять сторону ours")) {
                                    action = Some((change.clone(), "ours"));
                                }
                                if menu(ui, tr!("Use theirs", "Взять сторону theirs")) {
                                    action = Some((change.clone(), "theirs"));
                                }
                                if menu(
                                    ui,
                                    tr!("Mark conflict resolved", "Пометить конфликт решённым"),
                                ) {
                                    action = Some((change.clone(), "stage"));
                                }
                            } else if menu(
                                ui,
                                tr!("Discard file changes…", "Отбросить изменения файла…"),
                            ) {
                                action = Some((change.clone(), "discard"));
                            }
                        });
                    });
                }
            });
        if let Some((change, action)) = action {
            self.file_action(change, action);
        }
        ui.separator();
        if let Some(operation) = self.snapshot.operation {
            ui.horizontal(|ui| {
                ui.label(RichText::new(operation).color(accent(ui)).strong());
                if ui.button(tr!("Continue", "Продолжить")).clicked() {
                    self.simple(
                        tr!("Continue operation", "Продолжение"),
                        &[operation, "--continue"],
                    );
                }
                if ui.button(tr!("Abort…", "Отменить…")).clicked() {
                    self.ask_command(
                        tr!("Abort operation", "Отменить операцию"),
                        trf!("Abort {operation}?", "Прервать {operation}?"),
                        vec![operation.into(), "--abort".into()],
                    );
                }
                if operation != "merge" && ui.button(tr!("Skip…", "Пропустить…")).clicked()
                {
                    self.ask_command(
                        tr!("Skip commit", "Пропустить коммит"),
                        tr!("Skip the current step?", "Пропустить текущий шаг операции?"),
                        vec![operation.into(), "--skip".into()],
                    );
                }
            });
        }
        ui.label(RichText::new(tr!("Commit", "Коммит")).strong());
        ui.add(
            egui::TextEdit::singleline(&mut self.summary)
                .hint_text(tr!("Summary", "Краткое описание"))
                .desired_width(f32::INFINITY),
        );
        ui.add(
            egui::TextEdit::multiline(&mut self.description)
                .hint_text(tr!("Description", "Подробности"))
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        ui.add(
            egui::TextEdit::singleline(&mut self.coauthor)
                .hint_text(tr!("Co-author: Name <email>", "Соавтор · Имя <email>"))
                .desired_width(f32::INFINITY),
        );
        if self.snapshot.has_head {
            let old = self.amend;
            if ui
                .checkbox(
                    &mut self.amend,
                    tr!("Amend last commit", "Исправить последний коммит"),
                )
                .changed()
                && !old
                && self.summary.is_empty()
            {
                self.prefill_amend();
            }
        }
        let can_commit = self.amend
            || self.snapshot.changes.iter().any(|change| change.staged())
            || self.snapshot.operation == Some("merge");
        let commit = if self.amend {
            tr!("Amend commit", "Исправить коммит")
        } else {
            tr!("Commit changes", "Создать коммит")
        };
        if ui
            .add_enabled(
                can_commit && !self.summary.trim().is_empty(),
                action_button(ui, commit).min_size(egui::vec2(ui.available_width(), 33.0)),
            )
            .clicked()
        {
            self.commit();
        }
    }

    fn history_sidebar(&mut self, ui: &mut Ui) {
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text(tr!("Message, author, or SHA", "Сообщение, автор или SHA"))
                .desired_width(f32::INFINITY),
        );
        let entries = self.snapshot.commits.clone();
        egui::ScrollArea::vertical()
            .id_salt("history")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, commit) in entries.iter().enumerate() {
                    let id = short(&commit.id);
                    if !format!("{} {} {}", commit.subject, commit.author, commit.id)
                        .to_lowercase()
                        .contains(&self.filter.to_lowercase())
                    {
                        continue;
                    }
                    let response = ui.add_sized(
                        [ui.available_width(), 49.0],
                        egui::Button::new(format!(
                            "{}\n{}  ·  {}  ·  {id}",
                            commit.subject, commit.author, commit.date
                        ))
                        .selected(self.history == index)
                        .truncate(),
                    );
                    if response.clicked() {
                        self.history = index;
                        self.history_file = None;
                        self.load_diff(true);
                    }
                    response.context_menu(|ui| self.history_menu(ui, commit, index));
                }
            });
    }

    fn stash_sidebar(&mut self, ui: &mut Ui) {
        if ui
            .button(tr!("+ Stash changes…", "+ Сохранить изменения…"))
            .clicked()
        {
            self.form(FormKind::Stash);
        }
        let stashes = self.snapshot.stashes.clone();
        egui::ScrollArea::vertical()
            .id_salt("stash")
            .show(ui, |ui| {
                for (index, stash) in stashes.iter().enumerate() {
                    let response = ui.selectable_label(self.stash == index, stash);
                    if response.clicked() {
                        self.stash = index;
                        self.load_diff(true);
                    }
                    response.context_menu(|ui| self.stash_menu(ui, index));
                }
            });
    }

    fn pulls_sidebar(&mut self, ui: &mut Ui) {
        if ui.button(tr!("Refresh list", "Обновить список")).clicked() {
            self.load_pulls();
        }
        if ui
            .button(tr!("Create pull request…", "Создать pull request…"))
            .clicked()
        {
            self.form(FormKind::PullRequest);
        }
        if ui
            .button(tr!("Fetch branch by number…", "Скачать ветку по номеру…"))
            .clicked()
        {
            self.form(FormKind::FetchPr);
        }
    }

    fn diff_panel(&mut self, ui: &mut Ui) {
        if self.tab == Tab::Pulls {
            self.pull_panel(ui);
            return;
        }
        ui.horizontal(|ui| {
            match self.tab {
                Tab::Changes => {
                    let Some(change) = self
                        .snapshot
                        .changes
                        .iter()
                        .find(|item| Some(&item.path) == self.change.as_ref())
                    else {
                        ui.heading(tr!("Changes", "Изменения"));
                        return;
                    };
                    if ui
                        .add_enabled_ui(change.unstaged() && change.staged(), |ui| {
                            ui.selectable_value(
                                &mut self.staged_diff,
                                false,
                                tr!("Working tree", "Рабочая копия"),
                            )
                            .changed()
                                | ui.selectable_value(
                                    &mut self.staged_diff,
                                    true,
                                    tr!("Index", "Индекс"),
                                )
                                .changed()
                        })
                        .inner
                    {
                        self.load_diff(true);
                    }
                }
                Tab::History => {
                    ui.heading(tr!("Commit details", "Просмотр коммита"));
                    let mut selected = self.history_file.clone();
                    egui::ComboBox::from_id_salt("history_files")
                        .selected_text(
                            selected
                                .as_deref()
                                .map(file_name)
                                .unwrap_or_else(|| tr!("All files", "Все файлы").into()),
                        )
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut selected, None, tr!("All files", "Все файлы"));
                            for file in &self.history_files {
                                ui.selectable_value(
                                    &mut selected,
                                    Some(file.clone()),
                                    file.display().to_string(),
                                );
                            }
                        });
                    if selected != self.history_file {
                        self.history_file = selected;
                        self.load_diff(true);
                    }
                }
                Tab::Stashes => {
                    ui.heading(tr!("Stashed changes", "Сохранённые изменения"));
                    if !self.snapshot.stashes.is_empty() {
                        ui.menu_button(tr!("Actions", "Действия"), |ui| {
                            self.stash_menu(ui, self.stash)
                        });
                    }
                }
                Tab::Pulls => {}
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .selectable_label(
                        self.git.settings.split_diff,
                        tr!("Split diff", "Две колонки"),
                    )
                    .clicked()
                {
                    self.git.settings.split_diff = !self.git.settings.split_diff;
                    self.save();
                }
            });
        });
        if self.tab == Tab::Changes {
            if let Some(path) = &self.change {
                ui.label(
                    RichText::new(path.display().to_string())
                        .monospace()
                        .strong(),
                );
            }
        }
        ui.separator();
        if let Some(error) = &self.diff_error {
            ui.label(error);
        }
        let Some(diff) = &self.diff else {
            if self.diff_pending.is_some() || self.reader.is_some() && self.diff_error.is_none() {
                ui.spinner();
                ui.label(tr!("Reading repository...", "Чтение репозитория..."));
                return;
            }
            let (title, info) = match self.tab {
                Tab::Changes => (
                    tr!("Working tree is clean", "Рабочее дерево чистое"),
                    tr!(
                        "Changes will appear here as you edit files.",
                        "Когда вы измените файлы, GuIT покажет их здесь."
                    ),
                ),
                Tab::History => (
                    tr!("No commits yet", "История пуста"),
                    tr!(
                        "Files and diffs will appear here after the first commit.",
                        "После первого коммита здесь появятся его файлы и diff."
                    ),
                ),
                _ => (
                    tr!("No stashes yet", "Stash пуст"),
                    tr!(
                        "Stash changes to set them aside for later.",
                        "Сохраните изменения, чтобы отложить работу над ними."
                    ),
                ),
            };
            empty(ui, title, info);
            return;
        };
        if diff.text.trim().is_empty() {
            empty(
                ui,
                tr!("Empty diff", "Diff пуст"),
                tr!(
                    "Git returned no text changes for this version.",
                    "Git не вернул текстовых изменений для этой версии файла."
                ),
            );
        }
        let width = ui.available_width();
        let pending =
            self.diff_pending.is_some() || self.reader.as_ref().is_some_and(|read| !read.snapshot);
        let clicked = egui::ScrollArea::both()
            .id_salt(("diff", self.diff_scroll))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.spacing_mut().interact_size.y = 17.0;
                ui.add_enabled_ui(self.job.is_none() && !pending, |ui| {
                    diff.show(ui, self.git.settings.split_diff, self.staged_diff)
                })
                .inner
            })
            .inner;
        if let Some(patch) = clicked {
            let reverse = self.staged_diff;
            self.start(
                tr!("Updating index", "Обновление индекса"),
                move |git, repo| {
                    git.apply_hunk(repo, &patch, reverse)?;
                    Ok(Outcome::Message(
                        tr!("Index updated", "Индекс обновлён").into(),
                    ))
                },
            );
        }
    }

    fn welcome(&mut self, ui: &mut Ui) {
        ui.add_space((ui.available_height() * 0.23).min(160.0));
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(tr!("Open a repository", "Откройте репозиторий"))
                    .size(32.0)
                    .strong(),
            );
            ui.add_space(8.0);
            muted(
                ui,
                tr!(
                    "Browse changes, commit history, and Git branches.",
                    "GuIT показывает рабочее дерево, историю коммитов и состояние веток Git."
                ),
            );
            ui.add_space(22.0);
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                if ui
                    .add(
                        action_button(ui, tr!("Open a local folder", "Открыть локальную папку"))
                            .min_size(egui::vec2(235.0, 40.0)),
                    )
                    .clicked()
                {
                    self.form(FormKind::Open);
                }
                if ui
                    .add(
                        egui::Button::new(tr!("Clone from URL", "Клонировать по URL"))
                            .min_size(egui::vec2(235.0, 36.0)),
                    )
                    .clicked()
                {
                    self.form(FormKind::Clone);
                }
                if ui
                    .add(
                        egui::Button::new(tr!("Create repository", "Создать репозиторий"))
                            .min_size(egui::vec2(235.0, 36.0)),
                    )
                    .clicked()
                {
                    self.form(FormKind::Init);
                }
            });
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll_job(ctx);
        self.poll_reader();
        let previous_selection = self.change.clone();
        if self.job.is_none()
            && self.reader.is_none()
            && self.refreshed.elapsed() >= Duration::from_secs(3)
        {
            self.refresh();
        }
        ctx.request_repaint_after(Duration::from_millis(
            if self.job.is_some()
                || self.reader.is_some()
                || self.refresh_pending
                || self.diff_pending.is_some()
            {
                70
            } else {
                750
            },
        ));
        if self.job.is_none()
            && self.form.is_none()
            && self.confirm.is_none()
            && self.rewrite.is_none()
        {
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::N)) {
                self.form(FormKind::Init);
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::O)) {
                self.form(FormKind::Open);
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::R)) {
                self.refresh();
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Num1)) {
                self.switch_tab(Tab::Changes);
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Num2)) {
                self.switch_tab(Tab::History);
            }
        }
        egui::TopBottomPanel::top("toolbar")
            .frame(panel_frame(ctx, 10))
            .show(ctx, |ui| self.toolbar(ui));
        egui::TopBottomPanel::bottom("status")
            .frame(panel_frame(ctx, 7))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(job) = &self.job {
                        ui.spinner();
                        ui.label(&job.label);
                    } else if let Some(error) = &self.error {
                        let first = error.lines().next().unwrap_or(tr!("Error", "Ошибка"));
                        ui.add(
                            egui::Label::new(
                                RichText::new(first).color(ui.visuals().error_fg_color),
                            )
                            .truncate(),
                        )
                        .on_hover_text(error);
                    } else if self.status.is_empty() {
                        muted(
                            ui,
                            self.repo
                                .as_deref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default(),
                        );
                    } else {
                        ui.add(egui::Label::new(&self.status).truncate())
                            .on_hover_text(&self.status);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.error.is_some()
                            && ui.small_button(tr!("Details", "Подробнее")).clicked()
                        {
                            ctx.memory_mut(|m| {
                                m.data.insert_temp(egui::Id::new("error_dialog"), true)
                            });
                        }
                        muted(
                            ui,
                            if self.snapshot.upstream.is_empty() {
                                "GuIT".to_owned()
                            } else {
                                self.snapshot.upstream.clone()
                            },
                        );
                    });
                });
            });
        if self.repo.is_some() {
            egui::SidePanel::left("sidebar")
                .default_width(345.0)
                .width_range(287.0..=500.0)
                .frame(panel_frame(ctx, 10))
                .show(ctx, |ui| self.workspace_sidebar(ui));
            if previous_selection != self.change {
                self.load_diff(true);
            }
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(ctx.style().visuals.extreme_bg_color)
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ctx, |ui| {
                if self.repo.is_some() {
                    self.diff_panel(ui);
                } else {
                    self.welcome(ui);
                }
            });
        self.show_form(ctx);
        self.show_confirmation(ctx);
        self.show_rewrite(ctx);
        self.show_error(ctx);
    }
}

fn read_git(git: &Git, repo: &Path, request: ReadKind) -> Result<ReadResult> {
    let (bytes, can_stage, files) = match request {
        ReadKind::Snapshot => return Ok(ReadResult::Snapshot(Box::new(git.snapshot(repo)?))),
        ReadKind::Changes(change, staged) => (
            git.diff(repo, &change, staged)?,
            !change.conflicted() && !git.settings.ignore_space,
            Vec::new(),
        ),
        ReadKind::History(id, file) => {
            let files = git.files_in_commit(repo, &id)?;
            let file = file
                .as_deref()
                .filter(|file| files.iter().any(|candidate| candidate == file));
            (git.commit_diff(repo, &id, file)?, false, files)
        }
        ReadKind::Stash(index) => (
            git.run_preview(
                repo,
                [
                    "stash",
                    "show",
                    "-p",
                    "--include-untracked",
                    &format!("stash@{{{index}}}"),
                ],
            )?,
            false,
            Vec::new(),
        ),
    };
    Ok(ReadResult::Diff(Diff::from_bytes(bytes, can_stage), files))
}

fn panel_frame(ctx: &egui::Context, margin: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(ctx.style().visuals.panel_fill)
        .inner_margin(egui::Margin::same(margin))
        .stroke(egui::Stroke::new(
            1.0_f32,
            ctx.style().visuals.widgets.noninteractive.bg_stroke.color,
        ))
}

fn accent(ui: &Ui) -> Color32 {
    if !ui.visuals().dark_mode {
        Color32::from_rgb(99, 68, 173)
    } else {
        Color32::from_rgb(194, 169, 255)
    }
}

fn action_button(ui: &Ui, label: &str) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.to_owned())
            .strong()
            .color(Color32::WHITE),
    )
    .fill(if !ui.visuals().dark_mode {
        Color32::from_rgb(100, 72, 179)
    } else {
        Color32::from_rgb(108, 76, 187)
    })
}

fn muted(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).weak());
}

fn empty(ui: &mut Ui, title: &str, message: &str) {
    ui.add_space((ui.available_height() * 0.24).min(130.0));
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).size(24.0).strong());
        ui.add_space(5.0);
        muted(ui, message);
    });
}

fn menu(ui: &mut Ui, title: &str) -> bool {
    if ui.button(title).clicked() {
        ui.close_menu();
        true
    } else {
        false
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn short(id: &str) -> &str {
    &id[..id.len().min(9)]
}

fn command_message(bytes: Vec<u8>, fallback: &str) -> Outcome {
    let output = String::from_utf8_lossy(&bytes);
    Outcome::Message(if output.trim().is_empty() {
        trf!("{fallback} completed", "{fallback} · готово")
    } else {
        output.trim().to_owned()
    })
}

pub fn style(ctx: &egui::Context, light: bool) {
    let mut style = egui::Style::default();
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size.y = 26.0;
    style.spacing.window_margin = egui::Margin::same(16);
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
    let mut v = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    if light {
        v.panel_fill = Color32::from_rgb(249, 246, 254);
        v.extreme_bg_color = Color32::from_rgb(255, 253, 255);
        v.selection.bg_fill = Color32::from_rgb(224, 214, 249);
    } else {
        v.panel_fill = Color32::from_rgb(27, 24, 35);
        v.window_fill = Color32::from_rgb(31, 27, 42);
        v.extreme_bg_color = Color32::from_rgb(20, 19, 28);
        v.faint_bg_color = Color32::from_rgb(36, 31, 48);
        v.selection.bg_fill = Color32::from_rgb(59, 45, 85);
        v.selection.stroke.color = Color32::from_rgb(228, 213, 255);
        v.widgets.noninteractive.bg_stroke.color = Color32::from_rgb(58, 50, 72);
        v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(222, 216, 236);
        v.widgets.inactive.bg_fill = Color32::from_rgb(40, 35, 54);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(39, 34, 52);
        v.widgets.hovered.bg_fill = Color32::from_rgb(64, 51, 91);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(56, 46, 77);
        v.widgets.active.bg_fill = Color32::from_rgb(76, 57, 110);
    }
    style.visuals = v;
    ctx.set_style(style);
}
