use super::*;
use eframe::egui::{Context, Modal};
use serde_json::json;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::process::Command;

impl App {
    pub(super) fn form(&mut self, kind: FormKind) {
        let (a, b, c) = match kind {
            FormKind::Settings => (
                self.git.settings.name.clone(),
                self.git.settings.email.clone(),
                self.git.settings.github_token.clone(),
            ),
            FormKind::RenameBranch => (self.snapshot.branch.clone(), String::new(), String::new()),
            FormKind::Remote => ("origin".into(), String::new(), String::new()),
            FormKind::Publish => (self.repo_name(), String::new(), String::new()),
            FormKind::Init => (String::new(), "main".into(), String::new()),
            _ => (String::new(), String::new(), String::new()),
        };
        self.error = None;
        self.form = Some(Form {
            kind,
            a,
            b,
            c,
            folder: self
                .git
                .settings
                .repository_folder
                .as_ref()
                .map(|path| self.git.absolute(path))
                .unwrap_or_else(|| self.git.home.join("repositories"))
                .display()
                .to_string(),
            existing_folder: false,
            existing_path: String::new(),
            remember_folder: false,
            flag: match kind {
                FormKind::Settings => self.git.settings.russian,
                FormKind::Publish | FormKind::Stash => true,
                _ => false,
            },
        });
        if kind == FormKind::GitHubClone {
            self.start(
                tr!(
                    "Loading GitHub repositories",
                    "Загрузка репозиториев GitHub"
                ),
                |git, _| {
                    let mut repos = Vec::new();
                    for page in 1..=10 {
                        let result = git.github(
                            "GET",
                            &format!("/user/repos?per_page=100&sort=updated&page={page}"),
                            None,
                        )?;
                        let items = result.as_array().ok_or(tr!(
                            "Invalid GitHub repository list",
                            "Некорректный список GitHub"
                        ))?;
                        repos.extend(items.iter().filter_map(|repo| {
                            Some((
                                repo["full_name"].as_str()?.into(),
                                repo["clone_url"].as_str()?.into(),
                            ))
                        }));
                        if items.len() < 100 {
                            break;
                        }
                    }
                    Ok(Outcome::GitHubRepos(repos))
                },
            );
        }
    }

    pub(super) fn repository_menu(&mut self, ui: &mut Ui) {
        for (label, kind) in [
            (
                tr!(
                    "Open local repository…     Ctrl+O",
                    "Открыть локальный…     Ctrl+O"
                ),
                FormKind::Open,
            ),
            (
                tr!(
                    "Create repository…     Ctrl+N",
                    "Создать репозиторий…     Ctrl+N"
                ),
                FormKind::Init,
            ),
            (tr!("Clone from URL…", "Клонировать URL…"), FormKind::Clone),
            (
                tr!("Clone from GitHub…", "Клонировать с GitHub…"),
                FormKind::GitHubClone,
            ),
        ] {
            if menu(ui, label) {
                self.form(kind);
            }
        }
        let Some(repo) = self.repo.clone() else {
            return;
        };
        ui.separator();
        if menu(
            ui,
            tr!("Show in file manager", "Показать в файловом менеджере"),
        ) {
            self.launch(repo.as_os_str());
        }
        if menu(ui, tr!("Copy path", "Скопировать путь")) {
            ui.ctx().copy_text(repo.display().to_string());
        }
        if menu(ui, tr!("Open in editor", "Открыть в редакторе")) {
            match std::env::var_os("VISUAL").or_else(|| std::env::var_os("EDITOR")) {
                Some(editor) => match Command::new(editor).arg(&repo).spawn() {
                    Ok(_) => {}
                    Err(error) => self.error = Some(git::err(error)),
                },
                None => {
                    self.error = Some(
                        tr!(
                            "Set VISUAL or EDITOR to an editor executable.",
                            "Укажите исполняемый файл редактора в VISUAL или EDITOR."
                        )
                        .into(),
                    )
                }
            }
        }
        if menu(
            ui,
            tr!("Add or edit remote…", "Добавить или изменить remote…"),
        ) {
            self.form(FormKind::Remote);
        }
        if !self.snapshot.remotes.is_empty() {
            ui.menu_button(
                tr!("Copy remote URL", "Скопировать URL remote"),
                |ui| {
                    for remote in self.snapshot.remotes.clone() {
                        if menu(ui, &remote) {
                            self.start(
                                tr!("Reading remote URL", "Чтение URL"),
                                move |git, repo| {
                                    let url =
                                        git.text(repo, &["remote", "get-url", "--", &remote])?;
                                    Ok(Outcome::Clipboard(url.trim().to_owned()))
                                },
                            );
                        }
                    }
                },
            );
            ui.menu_button(tr!("Remove remote", "Удалить remote"), |ui| {
                for remote in self.snapshot.remotes.clone() {
                    if menu(ui, &remote) {
                        self.ask_command(
                            tr!("Remove remote", "Удалить remote"),
                            trf!("Remove remote {remote}?", "Удалить remote {remote}?"),
                            vec!["remote".into(), "remove".into(), "--".into(), remote],
                        );
                    }
                }
            });
        }
        if menu(ui, tr!("Add submodule…", "Добавить подмодуль…")) {
            self.form(FormKind::Submodule);
        }
        if menu(ui, tr!("Update submodules", "Обновить подмодули")) {
            self.simple(
                tr!("Submodules", "Подмодули"),
                &["submodule", "update", "--init", "--recursive"],
            );
        }
        if menu(ui, tr!("Worktrees…", "Рабочие деревья…")) {
            self.form(FormKind::Worktree);
        }
        if menu(ui, tr!("Remove from list", "Убрать из списка")) {
            let removed = self.git.store_path(&repo);
            self.git
                .settings
                .repositories
                .retain(|candidate| candidate != &removed);
            self.git.settings.active = None;
            self.repo = None;
            self.snapshot = Snapshot::default();
            self.diff = None;
            self.save();
        }
    }

    pub(super) fn repo_picker(&mut self, ui: &mut Ui) {
        ui.set_min_width(260.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text(tr!("Find a repository", "Найти репозиторий")),
        );
        let mut selected = None;
        egui::ScrollArea::vertical()
            .max_height(330.0)
            .show(ui, |ui| {
                for path in &self.git.settings.repositories {
                    let path = self.git.absolute(path);
                    if !path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&self.search.to_lowercase())
                    {
                        continue;
                    }
                    let response = ui
                        .selectable_label(self.repo.as_ref() == Some(&path), file_name(&path))
                        .on_hover_text(path.display().to_string());
                    if response.clicked() {
                        selected = Some(path);
                        ui.close_menu();
                    }
                }
            });
        if let Some(path) = selected {
            self.open(&path);
        }
        ui.separator();
        for (text, kind) in [
            (tr!("Open…", "Открыть…"), FormKind::Open),
            (tr!("Create…", "Создать…"), FormKind::Init),
            (tr!("Clone…", "Клонировать…"), FormKind::Clone),
        ] {
            if menu(ui, text) {
                self.form(kind);
            }
        }
    }

    pub(super) fn branch_menu(&mut self, ui: &mut Ui) {
        if menu(ui, tr!("New branch…", "Новая ветка…")) {
            self.form(FormKind::Branch);
        }
        if menu(ui, tr!("Rename current branch…", "Переименовать текущую…"))
        {
            self.form(FormKind::RenameBranch);
        }
        if menu(
            ui,
            tr!("Merge into current branch…", "Слить ветку с текущей…"),
        ) {
            self.form(FormKind::Merge);
        }
        if menu(ui, tr!("Rebase current branch…", "Перебазировать текущую…"))
        {
            self.form(FormKind::Rebase);
        }
        if menu(ui, tr!("Pull with rebase", "Pull с rebase")) {
            self.simple(
                tr!("Pull with rebase", "Pull с rebase"),
                &["pull", "--rebase"],
            );
        }
        if menu(ui, tr!("Force push with lease…", "Force push с проверкой…")) {
            self.ask(
                "Force push",
                tr!(
                    "Overwrite the remote branch if it has not changed since the last fetch?",
                    "Перезаписать удалённую ветку, если она не изменилась после последнего Fetch?"
                ),
                |git, repo| push(git, repo, true),
            );
        }
        if menu(ui, tr!("Create tag…", "Создать тег…")) {
            self.form(FormKind::Tag);
        }
        if !self.snapshot.tags.is_empty() {
            ui.menu_button(tr!("Tags", "Теги"), |ui| {
                let default_remote = self
                    .snapshot
                    .remotes
                    .iter()
                    .find(|name| name.as_str() == "origin")
                    .or_else(|| self.snapshot.remotes.first())
                    .cloned();
                egui::ScrollArea::vertical()
                    .max_height(350.0)
                    .show(ui, |ui| {
                        for tag in self.snapshot.tags.clone() {
                            ui.menu_button(&tag, |ui| {
                                if menu(ui, tr!("Check out tagged commit", "Открыть коммит тега"))
                                {
                                    self.command(
                                        tr!("Check out tag", "Checkout тега"),
                                        vec![
                                            "switch".into(),
                                            "--detach".into(),
                                            "--".into(),
                                            format!("refs/tags/{tag}"),
                                        ],
                                    );
                                }
                                if let Some(remote) = &default_remote {
                                    if menu(ui, tr!("Push tag", "Отправить тег")) {
                                        self.command(
                                            tr!("Push tag", "Push тега"),
                                            vec![
                                                "push".into(),
                                                "--".into(),
                                                remote.clone(),
                                                format!("refs/tags/{tag}"),
                                            ],
                                        );
                                    }
                                }
                                if menu(ui, tr!("Delete local tag…", "Удалить локальный тег…"))
                                {
                                    self.ask_command(
                                        tr!("Delete tag", "Удалить тег"),
                                        trf!(
                                            "Delete local tag {tag}?",
                                            "Удалить локальный тег {tag}?"
                                        ),
                                        vec!["tag".into(), "-d".into(), "--".into(), tag.clone()],
                                    );
                                }
                            });
                        }
                    });
            });
        }
    }

    pub(super) fn branch_picker(&mut self, ui: &mut Ui) {
        ui.set_min_width(265.0);
        if menu(ui, tr!("+ New branch…", "+ Новая ветка…")) {
            self.form(FormKind::Branch);
        }
        let mut choices = Vec::new();
        for reference in &self.snapshot.branches {
            if let Some(local) = reference.strip_prefix("refs/heads/") {
                choices.push((local.to_owned(), true));
            } else if let Some(remote) = reference.strip_prefix("refs/remotes/") {
                if !remote.ends_with("/HEAD") {
                    choices.push((remote.to_owned(), false));
                }
            }
        }
        egui::ScrollArea::vertical()
            .max_height(390.0)
            .show(ui, |ui| {
                for (name, local) in choices {
                    let response = ui.selectable_label(
                        local && name == self.snapshot.branch,
                        if local {
                            name.clone()
                        } else {
                            format!("remote/{name}")
                        },
                    );
                    if response.clicked() {
                        ui.close_menu();
                        let args = if local {
                            vec!["switch", "--", &name]
                        } else {
                            vec!["switch", "--track", "--", &name]
                        };
                        self.simple(tr!("Switching branch", "Переключение ветки"), &args);
                    }
                    if local && name != self.snapshot.branch {
                        response.context_menu(|ui| {
                            if menu(ui, tr!("Delete local branch…", "Удалить локальную ветку…"))
                            {
                                self.ask_command(
                                    tr!("Delete branch", "Удалить ветку"),
                                    trf!(
                                        "Delete merged branch {name}?",
                                        "Удалить слитую ветку {name}?"
                                    ),
                                    vec!["branch".into(), "-d".into(), "--".into(), name.clone()],
                                );
                            }
                        });
                    }
                }
            });
    }

    pub(super) fn github_menu(&mut self, ui: &mut Ui) {
        if menu(ui, tr!("Open on GitHub", "Открыть на GitHub")) {
            self.start(
                tr!("Reading GitHub URL", "Чтение адреса GitHub"),
                |git, repo| {
                    Ok(Outcome::Browser(format!(
                        "https://github.com/{}",
                        slug(git, repo)?
                    )))
                },
            );
        }
        if menu(ui, tr!("Publish repository…", "Опубликовать репозиторий…"))
        {
            self.form(FormKind::Publish);
        }
        if menu(ui, "Pull requests") {
            self.switch_tab(Tab::Pulls);
        }
        if menu(ui, tr!("Create pull request…", "Создать pull request…")) {
            self.form(FormKind::PullRequest);
        }
        if menu(
            ui,
            tr!("Fetch pull request branch…", "Скачать ветку pull request…"),
        ) {
            self.form(FormKind::FetchPr);
        }
        if menu(ui, tr!("GitHub account…", "Аккаунт GitHub…")) {
            self.form(FormKind::Settings);
        }
    }

    pub(super) fn push(&mut self) {
        self.start("Push", |git, repo| push(git, repo, false));
    }

    pub(super) fn stage_paths(&mut self, paths: Vec<PathBuf>, include: bool) {
        if paths.is_empty() {
            return;
        }
        let has_head = self.snapshot.has_head;
        self.start(
            tr!("Updating index", "Обновление индекса"),
            move |git, repo| {
                git.stage(repo, &paths, include, has_head)?;
                Ok(Outcome::Message(
                    tr!("Index updated", "Индекс обновлён").into(),
                ))
            },
        );
    }

    pub(super) fn file_action(&mut self, change: Change, action: &str) {
        match action {
            "stage" | "unstage" => self.stage_paths(vec![change.path], action == "stage"),
            "open" => {
                if let Some(repo) = &self.repo {
                    self.launch(repo.join(change.path).as_os_str());
                }
            }
            "ours" | "theirs" => {
                let side = format!("--{action}");
                self.start(
                    tr!("Selecting file version", "Выбор версии файла"),
                    move |git, repo| {
                        git.run(
                            repo,
                            [
                                git::os("checkout"),
                                git::os(&side),
                                git::os("--"),
                                change.path.as_os_str(),
                            ],
                        )?;
                        Ok(Outcome::Message(
                            tr!(
                                "Version selected. Review the file and stage it.",
                                "Версия файла выбрана. Проверьте её и добавьте в индекс."
                            )
                            .into(),
                        ))
                    },
                );
            }
            _ => {
                let label = trf!(
                    "Discard uncommitted changes in {}?",
                    "Отбросить незакоммиченные изменения в {}?",
                    change.path.display()
                );
                let has_head = self.snapshot.has_head;
                self.ask(
                    tr!("Discard file changes", "Отбросить изменения файла"),
                    label,
                    move |git, repo| {
                        if change.code == *b"??" || (!has_head && change.staged()) {
                            if change.staged() {
                                git.stage(
                                    repo,
                                    std::slice::from_ref(&change.path),
                                    false,
                                    has_head,
                                )?;
                            }
                            git.run(
                                repo,
                                [
                                    git::os("clean"),
                                    git::os("-f"),
                                    git::os("--"),
                                    change.path.as_os_str(),
                                ],
                            )?;
                        } else {
                            git.run(
                                repo,
                                [
                                    git::os("restore"),
                                    git::os("--source=HEAD"),
                                    git::os("--staged"),
                                    git::os("--worktree"),
                                    git::os("--"),
                                    change.path.as_os_str(),
                                ],
                            )?;
                        }
                        Ok(Outcome::Message(
                            tr!("File changes discarded", "Изменения файла отброшены").into(),
                        ))
                    },
                );
            }
        }
    }

    pub(super) fn prefill_amend(&mut self) {
        let message = self.snapshot.head_message.trim_end();
        let (subject, body) = message.split_once('\n').unwrap_or((message, ""));
        self.summary = subject.into();
        self.description = body.trim().into();
    }

    pub(super) fn commit(&mut self) {
        let mut message = self.summary.trim().to_owned();
        if !self.description.trim().is_empty() {
            message.push_str(&format!("\n\n{}", self.description.trim()));
        }
        if !self.coauthor.trim().is_empty() {
            let coauthors: Option<Vec<_>> = self
                .coauthor
                .split(';')
                .map(|author| {
                    let author = author.trim();
                    let (name, email) = author.split_once('<')?;
                    let email = email.strip_suffix('>')?;
                    (!name.trim().is_empty()
                        && email.contains('@')
                        && !email.contains([' ', '<', '>'])
                        && !author.contains(['\n', '\r']))
                    .then(|| format!("Co-authored-by: {author}"))
                })
                .collect();
            let Some(coauthors) = coauthors else {
                self.error = Some(tr!("Enter a co-author as Name <email>. Separate multiple co-authors with a semicolon.", "Укажите соавтора в формате Имя <email>. Разделяйте нескольких соавторов точкой с запятой.").into());
                return;
            };
            message.push_str(&format!("\n\n{}", coauthors.join("\n")));
        }
        let amend = self.amend;
        self.start("Git commit", move |git, repo| {
            let mut args = vec!["commit", "-m", &message];
            if amend {
                args.push("--amend");
            }
            match git.run(repo, args) {
                Ok(_) => Ok(Outcome::Committed),
                Err(message)
                    if message.starts_with("Author identity unknown")
                        || message.starts_with("Committer identity unknown") =>
                {
                    Ok(Outcome::AuthorIdentityRequired)
                }
                Err(message) => Err(message),
            }
        });
    }

    pub(super) fn history_menu(&mut self, ui: &mut Ui, commit: &git::Commit, index: usize) {
        let id = &commit.id;
        if menu(ui, tr!("Copy SHA", "Копировать SHA")) {
            ui.ctx().copy_text(id.clone());
        }
        if menu(ui, tr!("Check out this commit", "Открыть этот коммит")) {
            self.command(
                tr!("Check out commit", "Checkout коммита"),
                vec!["switch".into(), "--detach".into(), "--".into(), id.clone()],
            );
        }
        if menu(
            ui,
            tr!(
                "Cherry-pick into current branch",
                "Cherry-pick в текущую ветку"
            ),
        ) {
            self.command("Cherry-pick", vec!["cherry-pick".into(), id.clone()]);
        }
        if menu(
            ui,
            tr!("Revert on current branch", "Revert в текущей ветке"),
        ) {
            self.command(
                "Revert",
                vec!["revert".into(), "--no-edit".into(), id.clone()],
            );
        }
        if menu(
            ui,
            tr!("Reset branch to this commit…", "Сбросить ветку к коммиту…"),
        ) {
            self.ask_command(
                tr!("Reset branch", "Сбросить ветку"),
                trf!(
                    "Move HEAD to {}? Changes will stay in the working tree.",
                    "Переместить HEAD на {}? Изменения останутся в рабочем дереве.",
                    short(id)
                ),
                vec!["reset".into(), "--mixed".into(), id.clone(), "--".into()],
            );
        }
        if index == 0
            && self.snapshot.commits.len() > 1
            && menu(ui, tr!("Undo last commit…", "Отменить последний коммит…"))
        {
            self.ask_command(
                tr!("Undo commit", "Отменить коммит"),
                tr!(
                    "Restore the last commit's changes to the index?",
                    "Вернуть изменения последнего коммита в индекс?"
                ),
                vec!["reset".into(), "--soft".into(), "HEAD^".into(), "--".into()],
            );
        }
        if menu(ui, tr!("Create tag here…", "Создать тег здесь…")) {
            self.form(FormKind::Tag);
            if let Some(form) = &mut self.form {
                form.b = id.clone();
            }
        }
        if index > 0
            && menu(
                ui,
                tr!(
                    "Reorder or squash commits…",
                    "Переставить или объединить коммиты…"
                ),
            )
        {
            self.prepare_rewrite(id);
        }
    }

    fn prepare_rewrite(&mut self, oldest: &str) {
        let oldest = oldest.to_owned();
        let commits = self.snapshot.commits.clone();
        self.start(
            tr!("Reading history", "Чтение истории"),
            move |git, repo| {
                let chain = git.text(repo, &["rev-list", "--first-parent", "HEAD"])?;
                let previous: Vec<_> = chain.lines().collect();
                let size = previous.iter().position(|&id| id == oldest).ok_or(tr!(
                    "The commit must be in the first-parent history of the current branch.",
                    "Коммит должен быть в основной цепочке текущей ветки."
                ))? + 1;
                let ids = &previous[..size];
                let base = previous.get(size).copied().unwrap_or_default();
                let range = if base.is_empty() {
                    "HEAD".into()
                } else {
                    format!("{base}..HEAD")
                };
                if !git
                    .text(repo, &["rev-list", "--merges", &range])?
                    .is_empty()
                {
                    return Err(tr!(
                        "This range contains merge commits.",
                        "Выбранный диапазон содержит merge-коммиты."
                    )
                    .into());
                }
                let commits: Vec<_> = ids
                    .iter()
                    .rev()
                    .map(|&id| {
                        commits
                            .iter()
                            .find(|commit| commit.id == id)
                            .cloned()
                            .ok_or_else(|| {
                                tr!(
                                    "Commit is outside the loaded history.",
                                    "Коммит вне загруженного диапазона."
                                )
                                .to_owned()
                            })
                    })
                    .collect::<Result<_>>()?;
                let message = commits
                    .iter()
                    .map(|commit| commit.subject.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                Ok(Outcome::Rewrite(Rewrite {
                    source: ids[0].into(),
                    base: base.into(),
                    commits,
                    squash: false,
                    message,
                }))
            },
        );
    }

    pub(super) fn stash_menu(&mut self, ui: &mut Ui, index: usize) {
        let id = format!("stash@{{{index}}}");
        if menu(ui, tr!("Apply", "Применить")) {
            self.simple("Stash apply", &["stash", "apply", "--index", &id]);
        }
        if menu(ui, tr!("Apply and drop", "Применить и удалить")) {
            self.simple("Stash pop", &["stash", "pop", "--index", &id]);
        }
        if menu(ui, tr!("Delete…", "Удалить…")) {
            self.ask_command(
                tr!("Drop stash", "Удалить stash"),
                trf!(
                    "Delete {id} and its stashed changes?",
                    "Удалить {id} и сохранённые в нём изменения?"
                ),
                vec!["stash".into(), "drop".into(), id],
            );
        }
    }

    pub(super) fn launch(&mut self, path: &std::ffi::OsStr) {
        if let Err(error) = Command::new("xdg-open").arg(path).spawn() {
            self.error = Some(git::err(error));
        }
    }

    pub(super) fn load_pulls(&mut self) {
        self.start(
            tr!("Loading pull requests", "Загрузка pull requests"),
            |git, repo| {
                let slug = slug(git, repo)?;
                let result = git.github(
                    "GET",
                    &format!("/repos/{slug}/pulls?state=all&per_page=100"),
                    None,
                )?;
                let pulls = result
                    .as_array()
                    .ok_or(tr!(
                        "Invalid pull request list",
                        "Некорректный список pull requests"
                    ))?
                    .iter()
                    .filter_map(|item| {
                        Some(Pull {
                            number: item["number"].as_u64()?,
                            title: item["title"].as_str()?.into(),
                            by: item["user"]["login"].as_str().unwrap_or_default().into(),
                            url: item["html_url"].as_str()?.into(),
                            state: if item["merged_at"].is_string() {
                                "merged".into()
                            } else {
                                item["state"].as_str().unwrap_or_default().into()
                            },
                        })
                    })
                    .collect();
                Ok(Outcome::Pulls(pulls))
            },
        );
    }

    pub(super) fn pull_panel(&mut self, ui: &mut Ui) {
        ui.heading("Pull requests");
        ui.separator();
        if self.pulls.is_empty() {
            empty(
                ui,
                tr!("No pull requests to show", "Список pull requests пуст"),
                tr!(
                    "Refresh the list for a GitHub repository. Set an API token in Settings.",
                    "Обновите список для репозитория GitHub. Для API нужен токен в настройках."
                ),
            );
        }
        let mut fetch = None;
        egui::ScrollArea::vertical()
            .id_salt("pulls")
            .show(ui, |ui| {
                for pull in &self.pulls {
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("#{}  {}", pull.number, pull.title)).strong(),
                            );
                            muted(ui, format!("{} · {}", pull.by, pull.state));
                        });
                        ui.horizontal(|ui| {
                            ui.hyperlink_to(tr!("Open on GitHub", "Открыть на GitHub"), &pull.url);
                            if ui
                                .add_enabled(
                                    self.job.is_none(),
                                    egui::Button::new(tr!("Fetch branch…", "Скачать ветку…")),
                                )
                                .clicked()
                            {
                                fetch = Some(pull.number);
                            }
                        });
                    });
                }
            });
        if let Some(number) = fetch {
            self.form(FormKind::FetchPr);
            if let Some(form) = &mut self.form {
                form.a = number.to_string();
            }
        }
    }

    pub(super) fn show_form(&mut self, ctx: &Context) {
        let Some(mut form) = self.form.take() else {
            return;
        };
        let mut submit = false;
        let mut cancel = false;
        let mut chosen_repo = None;
        let mut open_tree = None;
        let mut remove_tree = None;
        let modal = Modal::new(egui::Id::new("operation_form")).show(ctx, |ui| {
            ui.set_width(490.0);
            ui.heading(form.kind.title());
            let busy = self.job.is_some() && !matches!(form.kind, FormKind::Settings | FormKind::GitHubClone);
            ui.add_enabled_ui(!busy, |ui| match form.kind {
                FormKind::Open => {
                    self.folder_field(ui, tr!("Repository folder", "Папка репозитория"), &mut form.a);
                }
                FormKind::Init => {
                    ui.horizontal_wrapped(|ui| {
                        ui.radio_value(&mut form.existing_folder, false, tr!("Create a new folder", "Создать новую папку"));
                        ui.radio_value(&mut form.existing_folder, true, tr!("Use an existing folder", "Использовать существующую папку"));
                    });
                    if form.existing_folder {
                        muted(ui, tr!("Initialize Git in a folder that already contains your files.", "Git будет настроен в папке с вашими файлами."));
                    } else {
                        field(ui, tr!("Repository name", "Имя репозитория"), &mut form.a, "my-project", false);
                    }
                    self.destination_fields(ui, &mut form);
                    field(ui, tr!("Initial branch", "Начальная ветка"), &mut form.b, "main", false);
                    ui.checkbox(&mut form.flag, tr!("Create README.md", "Создать README.md"));
                }
                FormKind::Clone => {
                    field(ui, tr!("HTTPS, SSH, or absolute path", "HTTPS, SSH или абсолютный путь"), &mut form.a, "https://github.com/owner/repo.git", false);
                    let suggested = if form.a.trim().is_empty() { tr!("Name from URL", "Имя из URL") } else { clone_folder(form.a.trim()) };
                    field(ui, tr!("Folder name (optional)", "Имя папки (необязательно)"), &mut form.b, suggested, false);
                    self.destination_fields(ui, &mut form);
                }
                FormKind::GitHubClone => {
                    field(ui, tr!("Search", "Поиск"), &mut form.a, "owner/repository", false);
                    if let Some(job) = &self.job { ui.spinner(); muted(ui, job.label.clone()); }
                    if let Some(error) = &self.error { ui.label(error); }
                    egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                        for (name, url) in &self.github_repos {
                            if name.to_lowercase().contains(&form.a.to_lowercase()) && ui.button(name).clicked() {
                                chosen_repo = Some(url.clone());
                            }
                        }
                    });
                }
                FormKind::Branch => {
                    field(ui, tr!("Branch name", "Имя ветки"), &mut form.a, "feature/my-change", false);
                    field(ui, tr!("Start point (optional)", "Создать от (необязательно)"), &mut form.b, tr!("Current HEAD", "Текущий HEAD"), false);
                }
                FormKind::RenameBranch => field(ui, tr!("New name", "Новое имя"), &mut form.a, "", false),
                FormKind::Merge | FormKind::Rebase => {
                    field(ui, tr!("Branch or SHA", "Ветка или SHA"), &mut form.a, "main", false);
                    let mut refs = self.snapshot.branches.iter().filter_map(|reference| reference.strip_prefix("refs/heads/")
                        .or_else(|| reference.strip_prefix("refs/remotes/"))).filter(|reference| *reference != self.snapshot.branch && !reference.ends_with("/HEAD"));
                    if let Some(first) = refs.next() {
                        egui::ComboBox::from_id_salt("branch_form").selected_text(tr!("Choose a branch", "Выбрать ветку")).show_ui(ui, |ui| {
                            for reference in std::iter::once(first).chain(refs) {
                                ui.selectable_value(&mut form.a, reference.to_owned(), reference);
                            }
                        });
                    }
                    muted(ui, trf!("Current branch: {}", "Текущая ветка · {}", self.snapshot.branch));
                }
                FormKind::Remote => {
                    field(ui, tr!("Remote name", "Имя remote"), &mut form.a, "origin", false);
                    field(ui, "URL", &mut form.b, "https://github.com/owner/repo.git", false);
                }
                FormKind::Tag => {
                    field(ui, tr!("Tag name", "Имя тега"), &mut form.a, "v1.0.0", false);
                    field(ui, tr!("Commit", "Коммит"), &mut form.b, "HEAD", false);
                    field(ui, tr!("Annotated tag message", "Сообщение для аннотированного тега"), &mut form.c, tr!("Optional", "Необязательно"), false);
                }
                FormKind::Stash => {
                    field(ui, tr!("Description", "Описание"), &mut form.a, tr!("Optional", "Необязательно"), false);
                    ui.checkbox(&mut form.flag, tr!("Include untracked files", "Включить неотслеживаемые файлы"));
                }
                FormKind::Worktree => {
                    field(ui, tr!("New folder", "Новая папка"), &mut form.a, "my-project-worktree", false);
                    field(ui, tr!("New branch name", "Имя новой ветки"), &mut form.b, "feature/worktree", false);
                    self.destination_fields(ui, &mut form);
                    ui.separator();
                    egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                        for tree in &self.snapshot.worktrees {
                            ui.horizontal(|ui| {
                                if ui.button(tr!("Open", "Открыть")).clicked() { open_tree = Some(tree.clone()); }
                                if self.repo.as_ref() != Some(tree) && ui.button(tr!("Delete…", "Удалить…")).clicked() {
                                    remove_tree = Some(tree.clone());
                                }
                                muted(ui, tree.display().to_string());
                            });
                        }
                    });
                }
                FormKind::Submodule => {
                    field(ui, tr!("Submodule URL", "URL подмодуля"), &mut form.a, "https://github.com/owner/library.git", false);
                    field(ui, tr!("Path in repository", "Путь в репозитории"), &mut form.b, "vendor/library", false);
                }
                FormKind::Publish => {
                    field(ui, tr!("GitHub repository name", "Имя репозитория на GitHub"), &mut form.a, "my-project", false);
                    field(ui, tr!("Description", "Описание"), &mut form.b, tr!("Optional", "Необязательно"), false);
                    ui.checkbox(&mut form.flag, tr!("Private repository", "Приватный репозиторий"));
                    muted(ui, tr!("GuIT will create a repository in the token's account and push the current branch.", "GuIT создаст репозиторий в аккаунте токена и отправит текущую ветку."));
                }
                FormKind::PullRequest => {
                    field(ui, tr!("Title", "Заголовок"), &mut form.a, tr!("Pull request title", "Заголовок pull request"), false);
                    field(ui, tr!("Base branch", "Целевая ветка"), &mut form.b, "main", false);
                    ui.label(tr!("Description", "Описание"));
                    ui.add(egui::TextEdit::multiline(&mut form.c).desired_rows(4).desired_width(f32::INFINITY));
                    ui.checkbox(&mut form.flag, tr!("Draft", "Черновик"));
                    muted(ui, trf!("Head branch: {}", "Исходная ветка · {}", self.snapshot.branch));
                }
                FormKind::Settings => {
                    ui.horizontal(|ui| {
                        ui.label(tr!("Language", "Язык"));
                        ui.radio_value(&mut form.flag, false, "English");
                        ui.radio_value(&mut form.flag, true, "Русский");
                    });
                    field(ui, tr!("Git author name", "Имя автора Git"), &mut form.a, tr!("Full name", "Имя и фамилия"), false);
                    field(ui, tr!("Git author email", "Email автора Git"), &mut form.b, "name@example.com", false);
                    ui.separator();
                    ui.label(egui::RichText::new(tr!("GitHub account", "Аккаунт GitHub")).strong());
                    ui.horizontal(|ui| {
                        if ui.link(tr!("Create a GitHub account", "Создать аккаунт GitHub")).clicked() {
                            self.launch(git::os("https://github.com/signup"));
                        }
                        if ui.link(tr!("Create a personal access token", "Создать токен доступа")).clicked() {
                            self.launch(git::os("https://github.com/settings/personal-access-tokens/new"));
                        }
                    });
                    field(ui, "GitHub Personal Access Token", &mut form.c, "github_pat_…", true);
                    muted(ui, tr!("The token is stored in the local settings.json with 0600 permissions.", "Токен хранится в локальном settings.json с правами 0600."));
                    ui.horizontal(|ui| {
                        if ui.add_enabled(self.job.is_none(), egui::Button::new(tr!("Verify token", "Проверить токен"))).clicked() {
                            let token = form.c.trim().to_owned();
                            self.start(tr!("Verifying GitHub token", "Проверка GitHub"), move |git, _| {
                                let mut git = git.clone();
                                git.settings.github_token = token;
                                let user = git.github("GET", "/user", None)?;
                                Ok(Outcome::Message(format!("GitHub · {}", user["login"].as_str().unwrap_or(tr!("token verified", "токен принят")))))
                            });
                        }
                        if ui.button(tr!("Open data folder", "Открыть папку данных")).clicked() { self.launch(self.git.home.clone().as_os_str()); }
                    });
                    if let Some(job) = &self.job { ui.spinner(); muted(ui, job.label.clone()); }
                    else if let Some(error) = &self.error { ui.label(error); }
                    else if !self.status.is_empty() { muted(ui, self.status.clone()); }
                }
                FormKind::FetchPr => {
                    field(ui, tr!("Pull request number", "Номер pull request"), &mut form.a, "123", false);
                    field(ui, tr!("Local branch (optional)", "Локальная ветка (необязательно)"), &mut form.b, "pr/123", false);
                    ui.checkbox(&mut form.flag, tr!("Switch to the branch after fetching", "Переключиться на ветку после загрузки"));
                }
            });
            if !matches!(form.kind, FormKind::Settings | FormKind::GitHubClone) {
                if let Some(job) = &self.job {
                    ui.horizontal(|ui| { ui.spinner(); muted(ui, job.label.clone()); });
                } else if let Some(error) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
            }
            ui.add_space(9.0);
            ui.horizontal(|ui| {
                let label = match form.kind {
                    FormKind::Open => tr!("Open repository", "Открыть репозиторий"),
                    FormKind::Init => tr!("Create repository", "Создать репозиторий"),
                    FormKind::Clone => tr!("Clone repository", "Клонировать репозиторий"),
                    FormKind::Worktree => tr!("Create worktree", "Создать рабочее дерево"),
                    FormKind::Settings => tr!("Save", "Сохранить"),
                    _ => tr!("Run", "Выполнить"),
                };
                if form.kind != FormKind::GitHubClone {
                    submit = ui.add_enabled(self.job.is_none(), action_button(ui, label)).clicked();
                }
                cancel = ui.add_enabled(self.job.as_ref().is_none_or(|job| !job.close_form_on_success),
                    egui::Button::new(tr!("Close", "Закрыть"))).clicked();
            });
        });
        if let Some(path) = open_tree {
            self.open(&path);
            return;
        }
        if let Some(path) = remove_tree {
            self.ask(tr!("Remove worktree", "Удалить рабочее дерево"),
                trf!("Remove worktree {} and its folder? Git will check it for uncommitted changes.", "Удалить рабочее дерево {} и его папку? Git проверит, что в нём нет незакоммиченных изменений.", path.display()),
                move |git, repo| {
                    let result = git.run(repo, [git::os("worktree"), git::os("remove"), git::os("--"), path.as_os_str()])?;
                    Ok(command_message(result, tr!("Remove worktree", "Удалить рабочее дерево")))
                });
            return;
        }
        if let Some(url) = chosen_repo {
            self.form(FormKind::Clone);
            if let Some(form) = &mut self.form {
                form.a = url;
            }
        } else if submit {
            if let Err(error) = self.submit(&form) {
                self.error = Some(error);
                self.form = Some(form);
            } else if let Some(job) = &mut self.job {
                job.close_form_on_success = true;
                self.form = Some(form);
            }
        } else if self
            .job
            .as_ref()
            .is_some_and(|job| job.close_form_on_success)
            || !cancel && !modal.should_close()
        {
            self.form = Some(form);
        }
    }

    fn folder_field(&mut self, ui: &mut Ui, label: &str, path: &mut String) {
        ui.label(label);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.job.is_none(),
                    egui::Button::new(tr!("Choose folder…", "Выбрать папку…")),
                )
                .clicked()
            {
                let starting_folder = PathBuf::from(path.as_str());
                self.start(
                    tr!("Choosing a folder", "Выбор папки"),
                    move |_, _| choose_folder(&starting_folder).map(Outcome::FolderPicked),
                );
            }
            ui.add(
                egui::TextEdit::singleline(path)
                    .hint_text(tr!("/path/to/folder", "/путь/к/папке"))
                    .desired_width(ui.available_width()),
            );
        });
    }

    fn destination_fields(&mut self, ui: &mut Ui, form: &mut Form) {
        let label = if form.existing_folder {
            tr!("Repository folder", "Папка репозитория")
        } else {
            tr!("Parent folder", "Родительская папка")
        };
        let field = if form.existing_folder {
            &mut form.existing_path
        } else {
            &mut form.folder
        };
        self.folder_field(ui, label, field);
        if !form.existing_folder {
            let portable = self.git.home.join("repositories");
            if ui
                .add_enabled(
                    Path::new(&form.folder) != portable && self.job.is_none(),
                    egui::Button::new(tr!("Use portable folder", "Использовать портативную папку")),
                )
                .clicked()
            {
                form.folder = portable.display().to_string();
            }
            ui.checkbox(
                &mut form.remember_folder,
                tr!(
                    "Use this parent folder by default",
                    "Запомнить эту родительскую папку"
                ),
            );
        }
        if let Ok(path) = form_destination(form) {
            ui.label(tr!("Repository location", "Где появится репозиторий"));
            ui.add(egui::Label::new(RichText::new(path.display().to_string()).monospace()).wrap());
        }
    }

    fn submit(&mut self, form: &Form) -> Result<()> {
        let Form {
            kind,
            a,
            b,
            c,
            flag,
            ..
        } = form;
        let a = a.trim().to_owned();
        let b = b.trim().to_owned();
        let c = c.trim().to_owned();
        let flag = *flag;
        let required = |value: &str| {
            if value.is_empty() {
                Err(tr!(
                    "Fill in the required fields.",
                    "Заполните обязательные поля."
                )
                .to_owned())
            } else {
                Ok(())
            }
        };
        match kind {
            FormKind::Open => {
                let folder = PathBuf::from(a);
                if !folder.is_absolute() {
                    return Err(tr!(
                        "Enter the absolute path to the repository.",
                        "Введите абсолютный путь к репозиторию."
                    )
                    .into());
                }
                self.open(&folder);
            }
            FormKind::Init | FormKind::Clone => {
                let init = *kind == FormKind::Init;
                if !init {
                    required(&a)?;
                }
                let destination = form_destination(form)?;
                let existing = form.existing_folder;
                let remember = form.remember_folder && !existing;
                self.start(
                    if init {
                        tr!("Creating repository", "Создание репозитория")
                    } else {
                        tr!("Cloning", "Клонирование")
                    },
                    move |git, _| {
                        let dest = if init {
                            let branch = if b.is_empty() { "main" } else { &b };
                            initialize_repository(git, &destination, branch, existing, flag)?
                        } else {
                            let dest = new_destination(&destination)?;
                            let parent = dest.parent().expect("destination has a parent");
                            git.run(
                                parent,
                                [
                                    git::os("clone"),
                                    git::os("--"),
                                    git::os(&a),
                                    dest.as_os_str(),
                                ],
                            )?;
                            dest
                        };
                        repository_created(git, dest, remember)
                    },
                );
            }
            FormKind::Branch | FormKind::RenameBranch => {
                required(&a)?;
                let rename = *kind == FormKind::RenameBranch;
                self.start(tr!("Branch", "Ветка"), move |git, repo| {
                    validate_branch(git, repo, &a)?;
                    let result = if rename {
                        git.run(repo, ["branch", "-m", "--", &a])?
                    } else {
                        let mut args = vec!["switch", "-c", &a, "--"];
                        if !b.is_empty() {
                            args.push(&b);
                        }
                        git.run(repo, args)?
                    };
                    Ok(command_message(result, tr!("Branch", "Ветка")))
                });
            }
            FormKind::Merge | FormKind::Rebase => {
                required(&a)?;
                let merge = *kind == FormKind::Merge;
                let op = if merge { "merge" } else { "rebase" };
                self.start(
                    if merge {
                        tr!("Merging", "Слияние")
                    } else {
                        tr!("Rebasing", "Перебазирование")
                    },
                    move |git, repo| {
                        let target = revision(git, repo, &a)?;
                        let args = if merge {
                            vec![op, "--no-edit", "--", &target]
                        } else {
                            vec![op, "--", &target]
                        };
                        Ok(command_message(git.run(repo, args)?, op))
                    },
                );
            }
            FormKind::Remote => {
                required(&a)?;
                required(&b)?;
                self.start(
                    tr!("Configuring remote", "Настройка remote"),
                    move |git, repo| {
                        let exists = git.run(repo, ["remote", "get-url", "--", &a]).is_ok();
                        Ok(command_message(
                            git.run(
                                repo,
                                [
                                    "remote",
                                    if exists { "set-url" } else { "add" },
                                    "--",
                                    &a,
                                    &b,
                                ],
                            )?,
                            "Remote",
                        ))
                    },
                );
            }
            FormKind::Tag => {
                required(&a)?;
                self.start(
                    tr!("Creating tag", "Создание тега"),
                    move |git, repo| {
                        let target = revision(git, repo, if b.is_empty() { "HEAD" } else { &b })?;
                        let args = if c.is_empty() {
                            vec!["tag", "--", &a, &target]
                        } else {
                            vec!["tag", "-a", "-m", &c, "--", &a, &target]
                        };
                        Ok(command_message(git.run(repo, args)?, tr!("Tag", "Тег")))
                    },
                );
            }
            FormKind::Stash => {
                let mut args = vec!["stash".into(), "push".into()];
                if flag {
                    args.push("--include-untracked".into());
                }
                if !a.is_empty() {
                    args.extend(["-m".into(), a]);
                }
                self.command("Stash", args);
            }
            FormKind::Worktree => {
                required(&b)?;
                let destination = form_destination(form)?;
                let remember = form.remember_folder;
                self.start(
                    tr!("Creating worktree", "Создание рабочего дерева"),
                    move |git, repo| {
                        validate_branch(git, repo, &b)?;
                        let dest = new_destination(&destination)?;
                        git.run(
                            repo,
                            [
                                git::os("worktree"),
                                git::os("add"),
                                git::os("--relative-paths"),
                                git::os("-b"),
                                git::os(&b),
                                git::os("--"),
                                dest.as_os_str(),
                            ],
                        )?;
                        repository_created(git, dest, remember)
                    },
                );
            }
            FormKind::Submodule => {
                required(&a)?;
                required(&b)?;
                self.command(
                    tr!("Submodule", "Подмодуль"),
                    vec!["submodule".into(), "add".into(), "--".into(), a, b],
                );
            }
            FormKind::Publish => {
                required(&a)?;
                self.start(
                    tr!("Publishing to GitHub", "Публикация на GitHub"),
                    move |git, repo| {
                        let branch = publishable_branch(git, repo)?;
                        if git.text(repo, &["remote"])?.lines().any(|name| name == "origin") {
                            return Err(tr!("The origin remote already exists. Use Push for the existing repository.", "Remote origin уже настроен. Для существующего репозитория используйте Push.").into());
                        }
                        let published = git.github(
                            "POST",
                            "/user/repos",
                            Some(&json!({"name":a,"description":b,"private":flag})),
                        )?;
                        let url = published["clone_url"].as_str().ok_or(tr!(
                            "GitHub did not return the new repository URL.",
                            "GitHub не вернул URL нового репозитория"
                        ))?;
                        git.run(repo, ["remote", "add", "origin", url])
                            .map_err(|e| {
                                trf!(
                                    "GitHub created {url}. Could not configure origin: {e}",
                                    "GitHub создал {url}. Не удалось настроить origin: {e}"
                                )
                            })?;
                        let refspec = format!("HEAD:refs/heads/{branch}");
                        git.run(repo, ["push", "--set-upstream", "origin", &refspec])
                            .map_err(|e| {
                                trf!(
                                    "GitHub created {url}. Could not push the branch: {e}",
                                    "GitHub создал {url}. Не удалось отправить ветку: {e}"
                                )
                            })?;
                        Ok(Outcome::Message(trf!(
                            "Published: {url}",
                            "Опубликовано · {url}"
                        )))
                    },
                );
            }
            FormKind::PullRequest => {
                required(&a)?;
                required(&b)?;
                self.start(
                    tr!("Creating pull request", "Создание pull request"),
                    move |git, repo| {
                        let slug = slug(git, repo)?;
                        let branch = local_branch(git, repo)?;
                        let response = git.github(
                            "POST",
                            &format!("/repos/{slug}/pulls"),
                            Some(&json!({"title":a,"base":b,"head":branch,"body":c,"draft":flag})),
                        )?;
                        Ok(Outcome::Message(trf!(
                            "Pull request created: {}",
                            "Pull request создан · {}",
                            response["html_url"].as_str().unwrap_or("")
                        )))
                    },
                );
            }
            FormKind::Settings => {
                if !c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                    return Err(tr!(
                        "The token can contain letters, numbers, and underscores.",
                        "Токен может содержать буквы, цифры и подчёркивания."
                    )
                    .into());
                }
                if a.contains(['\n', '\r']) || b.contains(['\n', '\r']) {
                    return Err(tr!(
                        "Name and email must each be on a single line.",
                        "Имя и email должны быть однострочными."
                    )
                    .into());
                }
                let previous = self.git.settings.clone();
                self.git.settings.name = a;
                self.git.settings.email = b;
                self.git.settings.github_token = c;
                self.git.settings.russian = flag;
                if let Err(error) = self.git.save() {
                    self.git.settings = previous;
                    return Err(error);
                }
                crate::i18n::set_russian(flag);
                self.status = tr!("Settings saved", "Настройки сохранены").into();
                self.error = None;
            }
            FormKind::FetchPr => {
                let number = a.parse::<u64>().ok().filter(|n| *n > 0).ok_or(tr!(
                    "Enter a pull request number.",
                    "Введите номер pull request."
                ))?;
                let branch = if b.is_empty() {
                    format!("pr/{number}")
                } else {
                    b
                };
                self.start(
                    tr!(
                        "Fetching pull request branch",
                        "Загрузка ветки pull request"
                    ),
                    move |git, repo| {
                        validate_branch(git, repo, &branch)?;
                        let remote = github_remote(git, repo)?.0;
                        let result = git.run(
                            repo,
                            [
                                "fetch",
                                "--",
                                &remote,
                                &format!("refs/pull/{number}/head:refs/heads/{branch}"),
                            ],
                        )?;
                        if flag {
                            git.run(repo, ["switch", "--", &branch])?;
                        }
                        Ok(command_message(
                            result,
                            tr!("Pull request branch", "Ветка pull request"),
                        ))
                    },
                );
            }
            FormKind::GitHubClone => {}
        }
        Ok(())
    }

    pub(super) fn show_confirmation(&mut self, ctx: &Context) {
        let Some(mut confirm) = self.confirm.take() else {
            return;
        };
        let mut accept = false;
        let mut cancel = false;
        let modal = Modal::new(egui::Id::new("confirm")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(&confirm.title);
            ui.label(&confirm.body);
            ui.horizontal(|ui| {
                accept = ui
                    .add(action_button(ui, tr!("Confirm", "Подтвердить")))
                    .clicked();
                cancel = ui.button(tr!("Close", "Закрыть")).clicked();
            });
        });
        if accept {
            if let Some(job) = confirm.job.take() {
                self.start(confirm.title, job);
            }
        } else if !cancel && !modal.should_close() {
            self.confirm = Some(confirm);
        }
    }

    pub(super) fn show_rewrite(&mut self, ctx: &Context) {
        let Some(mut rewrite) = self.rewrite.take() else {
            return;
        };
        let mut accept = false;
        let mut cancel = false;
        let modal = Modal::new(egui::Id::new("rewrite")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading(tr!("Rewrite branch history", "Переписать историю ветки"));
            ui.label(tr!(
                "Commits are ordered oldest first. This operation changes their SHAs.",
                "Коммиты расположены от старого к новому. Операция изменит их SHA."
            ));
            let mut swap = None;
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for (i, commit) in rewrite.commits.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(i > 0, egui::Button::new(tr!("Up", "Выше")))
                                .clicked()
                            {
                                swap = Some((i, i - 1));
                            }
                            if ui
                                .add_enabled(
                                    i + 1 < rewrite.commits.len(),
                                    egui::Button::new(tr!("Down", "Ниже")),
                                )
                                .clicked()
                            {
                                swap = Some((i, i + 1));
                            }
                            ui.label(format!("{} · {}", short(&commit.id), commit.subject));
                        });
                    }
                });
            if let Some((a, b)) = swap {
                rewrite.commits.swap(a, b);
            }
            ui.checkbox(
                &mut rewrite.squash,
                tr!(
                    "Squash this range into a single commit",
                    "Объединить выбранный диапазон в один коммит"
                ),
            );
            if rewrite.squash {
                ui.add(
                    egui::TextEdit::multiline(&mut rewrite.message)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
            }
            ui.horizontal(|ui| {
                accept = ui
                    .add_enabled(
                        !rewrite.squash || !rewrite.message.trim().is_empty(),
                        action_button(ui, tr!("Rewrite history", "Переписать историю")),
                    )
                    .clicked();
                cancel = ui.button(tr!("Close", "Закрыть")).clicked();
            });
        });
        if accept {
            self.start(
                tr!("Rewriting history", "Переписывание истории"),
                move |git, repo| {
                    let current = revision(git, repo, "HEAD")?;
                    if current != rewrite.source {
                        return Err(tr!(
                            "HEAD has changed. Open the history editor again.",
                            "HEAD изменился. Откройте редактирование истории заново."
                        )
                        .into());
                    }
                    let plan = rewrite
                        .commits
                        .iter()
                        .enumerate()
                        .map(|(i, commit)| {
                            format!(
                                "{} {}\n",
                                if i > 0 && rewrite.squash {
                                    "squash"
                                } else {
                                    "pick"
                                },
                                commit.id
                            )
                        })
                        .collect::<String>();
                    let message = if rewrite.squash { &rewrite.message } else { "" };
                    Ok(command_message(
                        git.edit_history(repo, &rewrite.base, &plan, message)?,
                        tr!("Rebasing", "Перебазирование"),
                    ))
                },
            );
        } else if !cancel && !modal.should_close() {
            self.rewrite = Some(rewrite);
        }
    }

    pub(super) fn show_error(&mut self, ctx: &Context) {
        let id = egui::Id::new("error_dialog");
        if !ctx.memory(|m| m.data.get_temp::<bool>(id).unwrap_or_default()) {
            return;
        }
        let mut open = true;
        let error = self.error.clone().unwrap_or_default();
        egui::Window::new(tr!("Description", "Подробности"))
            .id(id)
            .open(&mut open)
            .default_width(550.0)
            .collapsible(false)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        ui.label(&error);
                    });
                if ui.button(tr!("Copy", "Скопировать")).clicked() {
                    ctx.copy_text(error);
                }
            });
        if !open {
            ctx.memory_mut(|m| m.data.insert_temp(id, false));
        }
    }
}

fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, secret: bool) {
    ui.label(label);
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .password(secret)
            .desired_width(f32::INFINITY),
    );
}

fn choose_folder(start: &Path) -> Result<Option<String>> {
    let output = Command::new("zenity")
        .args([
            "--file-selection",
            "--directory",
            tr!(
                "--title=Choose a folder for GuIT",
                "--title=Выберите папку для GuIT"
            ),
        ])
        .args(if start.is_absolute() && start.is_dir() {
            vec![format!("--filename={}/", start.display())]
        } else {
            Vec::new()
        })
        .output()
        .map_err(|error| {
            trf!(
                "The folder picker requires zenity. You can enter the path directly. {error}",
                "Для выбора папки требуется zenity. Путь можно ввести вручную. {error}"
            )
        })?;
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    if !output.status.success() {
        return Err(tr!(
            "Could not open the folder picker. Enter the path directly.",
            "Не удалось открыть выбор папки. Введите путь вручную."
        )
        .into());
    }
    let raw = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    let path = std::str::from_utf8(raw).map_err(|_| {
        tr!(
            "This folder name is not valid UTF-8.",
            "Название папки содержит символы вне UTF-8."
        )
    })?;
    Ok(Some(path.to_owned()))
}

fn clone_folder(source: &str) -> &str {
    let path = if Path::new(source).is_absolute() {
        source
    } else if source.contains("://") {
        source.split(['?', '#']).next().unwrap_or(source)
    } else {
        source.split_once(':').map_or(source, |(_, path)| path)
    };
    let name = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    name.strip_suffix(".git").unwrap_or(name)
}

fn form_destination(form: &Form) -> Result<PathBuf> {
    let folder = Path::new(if form.existing_folder {
        &form.existing_path
    } else {
        &form.folder
    });
    if !folder.is_absolute() {
        return Err(tr!(
            "Choose a folder or enter its absolute path.",
            "Выберите папку или введите абсолютный путь."
        )
        .into());
    }
    if form.existing_folder {
        return Ok(folder.to_owned());
    }
    let name = match form.kind {
        FormKind::Clone if form.b.trim().is_empty() => clone_folder(form.a.trim()),
        FormKind::Clone => form.b.trim(),
        _ => form.a.trim(),
    };
    use std::path::Component;
    let mut parts = Path::new(name).components();
    if !matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) || name.contains('/')
    {
        return Err(tr!(
            "Enter a single folder name.",
            "Укажите имя новой папки без пути."
        )
        .into());
    }
    Ok(folder.join(name))
}

fn existing_directory(path: &Path) -> Result<PathBuf> {
    let dir = path.canonicalize().map_err(|error| {
        trf!(
            "Could not open folder {}: {error}",
            "Не удалось открыть папку {}: {error}",
            path.display()
        )
    })?;
    if !dir.is_dir() {
        return Err(trf!(
            "This path is not a folder: {}",
            "Этот путь не является папкой: {}",
            path.display()
        ));
    }
    Ok(dir)
}

fn new_destination(path: &Path) -> Result<PathBuf> {
    let parent = path.parent().ok_or(tr!(
        "Choose a parent folder.",
        "Выберите родительскую папку."
    ))?;
    let name = path
        .file_name()
        .ok_or(tr!("Enter a folder name.", "Введите имя папки."))?;
    let dest = existing_directory(parent)?.join(name);
    match fs::symlink_metadata(&dest) {
        Ok(_) => Err(trf!(
            "This path already exists: {}",
            "Этот путь уже существует: {}",
            dest.display()
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(dest),
        Err(error) => Err(git::err(error)),
    }
}

fn initialize_repository(
    git: &Git,
    path: &Path,
    branch: &str,
    existing: bool,
    readme: bool,
) -> Result<PathBuf> {
    let dest = if existing {
        existing_directory(path)?
    } else {
        new_destination(path)?
    };
    let parent = dest.parent().unwrap_or(&dest);
    validate_branch(git, parent, branch)?;
    if existing {
        if git.home.starts_with(&dest) || dest == git.home.join("repositories") {
            return Err(tr!(
                "Choose a project folder. This folder is used by GuIT.",
                "Выберите папку проекта. Эта папка используется GuIT."
            )
            .into());
        }
        if dest.join(".git").symlink_metadata().is_ok()
            || git
                .text(&dest, &["rev-parse", "--is-bare-repository"])
                .is_ok_and(|value| value.trim() == "true")
        {
            return Err(tr!(
                "This folder already contains a Git repository. Use Open repository.",
                "В этой папке уже есть репозиторий. Используйте «Открыть репозиторий»."
            )
            .into());
        }
    } else {
        fs::create_dir(&dest).map_err(|error| {
            trf!(
                "Could not create folder {}: {error}",
                "Не удалось создать папку {}: {error}",
                dest.display()
            )
        })?;
    }
    let result = git.run(
        parent,
        [
            git::os("init"),
            git::os("--initial-branch"),
            git::os(branch),
            git::os("--"),
            dest.as_os_str(),
        ],
    );
    if let Err(error) = result {
        if !existing {
            let _ = fs::remove_dir(&dest);
        }
        return Err(error);
    }
    if readme {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dest.join("README.md"))
        {
            Ok(mut file) => writeln!(file, "# {}", file_name(&dest)).map_err(git::err)?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(trf!(
                    "The repository was created, but README.md could not be written: {error}",
                    "Репозиторий создан, но записать README.md не удалось: {error}"
                ));
            }
        }
    }
    Ok(dest)
}

fn repository_created(git: &Git, path: PathBuf, remember: bool) -> Result<Outcome> {
    let root = git.repo_root(&path)?;
    let default_folder = if remember {
        root.parent().map(Path::to_owned)
    } else {
        None
    };
    let message = trf!(
        "Repository ready: {}",
        "Репозиторий готов: {}",
        root.display()
    );
    Ok(Outcome::RepositoryCreated {
        root,
        default_folder,
        message,
    })
}

fn validate_branch(git: &Git, repo: &Path, name: &str) -> Result<()> {
    if name.starts_with('-') || name == "HEAD" || name.starts_with("@{") {
        return Err(tr!("Invalid branch name.", "Недопустимое имя ветки.").into());
    }
    git.run(repo, ["check-ref-format", &format!("refs/heads/{name}")])?;
    Ok(())
}

fn revision(git: &Git, repo: &Path, name: &str) -> Result<String> {
    Ok(git
        .text(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{name}^{{commit}}"),
            ],
        )?
        .trim()
        .to_owned())
}

fn local_branch(git: &Git, repo: &Path) -> Result<String> {
    git.text(repo, &["symbolic-ref", "--short", "HEAD"])
        .map(|name| name.trim().to_owned())
        .map_err(|_| {
            tr!(
                "Switch to a local branch.",
                "Переключитесь на локальную ветку."
            )
            .into()
        })
}

fn publishable_branch(git: &Git, repo: &Path) -> Result<String> {
    let branch = local_branch(git, repo)?;
    if !git.has_head(repo)? {
        return Err(tr!(
            "Create the first commit in Changes before publishing or pushing this branch.",
            "Создайте первый коммит во вкладке «Изменения», затем опубликуйте или отправьте ветку."
        )
        .into());
    }
    Ok(branch)
}

fn push(git: &Git, repo: &Path, force: bool) -> Result<Outcome> {
    let branch = publishable_branch(git, repo)?;
    let full = format!("refs/heads/{branch}");
    let info = git.text(
        repo,
        &[
            "for-each-ref",
            "--format=%(upstream:remotename)%00%(upstream:remoteref)",
            &full,
        ],
    )?;
    let (remote, dest) = info.trim().split_once('\0').unwrap_or_default();
    if !remote.is_empty() && !dest.is_empty() {
        let refspec = format!("{full}:{dest}");
        let mut args = vec!["push"];
        if force {
            args.push("--force-with-lease");
        }
        args.extend(["--", remote, &refspec]);
        return Ok(command_message(git.run(repo, args)?, "Push"));
    }
    if force {
        return Err(tr!(
            "Set an upstream for this branch first.",
            "Сначала настройте upstream для этой ветки."
        )
        .into());
    }
    let remotes = git.text(repo, &["remote"])?;
    let remote = if remotes.lines().any(|name| name == "origin") {
        "origin"
    } else {
        remotes.lines().next().ok_or(tr!(
            "Add a remote or publish the repository from the GitHub menu.",
            "Добавьте remote или опубликуйте репозиторий через меню GitHub."
        ))?
    };
    Ok(command_message(
        git.run(repo, ["push", "--set-upstream", "--", remote, &full])?,
        "Push",
    ))
}

fn github_remote(git: &Git, repo: &Path) -> Result<(String, String)> {
    let remotes = git.text(repo, &["remote"])?;
    for remote in
        std::iter::once("origin").chain(remotes.lines().filter(|&remote| remote != "origin"))
    {
        if let Ok(url) = git.text(repo, &["remote", "get-url", "--", remote]) {
            if let Some(slug) = git::github_slug(&url) {
                return Ok((remote.into(), slug));
            }
        }
    }
    Err(tr!(
        "Add a GitHub.com remote to this repository.",
        "Добавьте remote GitHub.com для этого репозитория."
    )
    .into())
}

fn slug(git: &Git, repo: &Path) -> Result<String> {
    github_remote(git, repo).map(|(_, slug)| slug)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new() -> Self {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir()
                .join(format!("guit-destination-{}-{time}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn wait_for_git(app: &mut App) {
        let ctx = Context::default();
        for _ in 0..400 {
            app.poll_job(&ctx);
            if app.job.is_none() {
                assert!(app.error.is_none(), "{:?}", app.error);
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("Git job timed out");
    }

    #[test]
    fn creates_and_clones_in_chosen_folders_and_remembers_the_parent() {
        let sandbox = Sandbox::new();
        let parent = sandbox.0.join("My Projects");
        fs::create_dir(&parent).unwrap();
        let (git, lock) = Git::load(&sandbox.0).unwrap();
        let mut app = App::new(git, lock, None);

        app.form(FormKind::Init);
        let mut form = app.form.take().unwrap();
        form.a = "My repo".into();
        form.b = "initial".into();
        form.flag = true;
        form.folder = parent.to_str().unwrap().into();
        form.remember_folder = true;
        let repo = parent.join("My repo");
        assert_eq!(form_destination(&form).unwrap(), repo);
        app.submit(&form).unwrap();
        wait_for_git(&mut app);
        assert!(repo.join(".git").is_dir());
        assert_eq!(app.repo.as_ref(), Some(&repo));
        assert_eq!(app.git.snapshot(&repo).unwrap().branch, "initial");

        app.git.settings.name = "GuIT Test".into();
        app.git.settings.email = "test@example.test".into();
        app.git.run(&repo, ["add", "README.md"]).unwrap();
        app.git
            .run(&repo, ["commit", "-m", "Initial commit"])
            .unwrap();
        app.form(FormKind::Clone);
        let mut form = app.form.take().unwrap();
        assert_eq!(Path::new(&form.folder), parent);
        form.a = repo.display().to_string();
        form.b = "Cloned repo".into();
        app.submit(&form).unwrap();
        wait_for_git(&mut app);
        assert_eq!(
            app.repo.as_deref(),
            Some(parent.join("Cloned repo").as_path())
        );
        assert!(parent.join("Cloned repo/README.md").is_file());

        drop(app);
        let (git, _lock) = Git::load(&sandbox.0).unwrap();
        assert_eq!(git.settings.repository_folder.as_ref(), Some(&parent));
    }

    #[test]
    fn initializes_existing_folders_without_overwriting_files() {
        let sandbox = Sandbox::new();
        let (git, _lock) = Git::load(&sandbox.0).unwrap();
        let project = sandbox.0.join("Existing project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("README.md"), "existing contents").unwrap();
        let dest = initialize_repository(&git, &project, "main", true, true).unwrap();
        assert_eq!(dest, project);
        assert!(dest.join(".git").is_dir());
        assert_eq!(
            fs::read_to_string(dest.join("README.md")).unwrap(),
            "existing contents"
        );
        assert!(initialize_repository(&git, &project, "main", true, false).is_err());
        assert!(initialize_repository(&git, &project, "main", false, false).is_err());
        assert!(initialize_repository(&git, &git.home, "main", true, false).is_err());
    }
    #[test]
    fn push_requires_a_first_commit_and_publishes_it_afterward() {
        let sandbox = Sandbox::new();
        let (mut git, _lock) = Git::load(&sandbox.0).unwrap();
        let project =
            initialize_repository(&git, &sandbox.0.join("project"), "main", false, true).unwrap();
        let remote = sandbox.0.join("remote.git");
        git.run(
            &sandbox.0,
            [git::os("init"), git::os("--bare"), remote.as_os_str()],
        )
        .unwrap();
        git.run(
            &project,
            [
                git::os("remote"),
                git::os("add"),
                git::os("origin"),
                remote.as_os_str(),
            ],
        )
        .unwrap();

        let Err(message) = push(&git, &project, false) else {
            panic!("An empty branch was accepted")
        };
        assert_eq!(
            message,
            "Create the first commit in Changes before publishing or pushing this branch."
        );
        assert!(git.text(&remote, &["for-each-ref"]).unwrap().is_empty());

        git.settings.name = "GuIT Test".into();
        git.settings.email = "test@example.test".into();
        git.run(&project, ["add", "README.md"]).unwrap();
        git.run(&project, ["commit", "-m", "Initial commit"])
            .unwrap();
        push(&git, &project, false).unwrap();
        assert_eq!(
            revision(&git, &project, "HEAD"),
            revision(&git, &remote, "refs/heads/main")
        );
    }
    #[test]
    fn missing_author_opens_settings_and_keeps_commit_summary() {
        let sandbox = Sandbox::new();
        let (git, lock) = Git::load(&sandbox.0).unwrap();
        let repo =
            initialize_repository(&git, &sandbox.0.join("project"), "main", false, true).unwrap();
        git.run(&repo, ["config", "--local", "user.useConfigOnly", "true"])
            .unwrap();
        git.run(&repo, ["add", "README.md"]).unwrap();
        let mut app = App::new(git, lock, None);
        app.set_repository(repo);
        app.summary = "Initial commit".into();

        app.commit();
        wait_for_git(&mut app);
        assert!(
            app.form
                .as_ref()
                .is_some_and(|form| form.kind == FormKind::Settings)
        );
        assert_eq!(app.summary, "Initial commit");
        assert!(!app.git.has_head(app.repo.as_deref().unwrap()).unwrap());

        let mut settings = app.form.take().unwrap();
        settings.a = "GuIT Test".into();
        settings.b = "test@example.test".into();
        app.submit(&settings).unwrap();
        app.commit();
        wait_for_git(&mut app);
        assert!(app.git.has_head(app.repo.as_deref().unwrap()).unwrap());
        assert!(app.summary.is_empty());
    }
}
