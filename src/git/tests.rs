use super::*;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "guit-test-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn repository(&self) -> (Git, File, PathBuf) {
        let (mut git, lock) = Git::load(&self.0).unwrap();
        git.settings.name = "GuIT Test".into();
        git.settings.email = "test@example.test".into();
        let repo = git.home.join("repositories/sample");
        git.run(
            &git.home,
            [os("init"), os("-b"), os("main"), repo.as_os_str()],
        )
        .unwrap();
        (git, lock, repo)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn stages_and_unstages_individual_lines_without_overwriting_other_edits() {
    let fixture = Fixture::new();
    let (git, _lock, repo) = fixture.repository();
    let path = PathBuf::from("a [literal] file.txt");
    let file = repo.join(&path);

    fs::write(&file, "start\nold\nend\n").unwrap();
    git.stage(&repo, std::slice::from_ref(&path), true, false)
        .unwrap();
    git.run(&repo, ["commit", "-m", "Initial"]).unwrap();
    fs::write(&file, "start\nnew\nmore\nend\n").unwrap();

    let status = git.snapshot(&repo).unwrap();
    assert_eq!(status.changes[0].path, path);
    let diff = git.diff(&repo, &status.changes[0], false).unwrap();
    let mut patches = hunk_patches(&diff);
    assert_eq!(patches.len(), 1);
    let hunk = patches.pop().unwrap();
    let only_new = select_patch_line(&hunk, 2, false).unwrap();
    git.apply_hunk(&repo, &only_new, false).unwrap();
    assert_eq!(
        git.text(&repo, &["show", ":a [literal] file.txt"]).unwrap(),
        "start\nold\nnew\nend\n"
    );

    let status = git.snapshot(&repo).unwrap();
    assert!(status.changes[0].staged() && status.changes[0].unstaged());
    let diff = git.diff(&repo, &status.changes[0], true).unwrap();
    let staged = hunk_patches(&diff).pop().unwrap();
    let only_new = select_patch_line(&staged, 2, true).unwrap();
    git.apply_hunk(&repo, &only_new, true).unwrap();
    assert_eq!(
        git.text(&repo, &["show", ":a [literal] file.txt"]).unwrap(),
        "start\nold\nend\n"
    );
    assert_eq!(fs::read_to_string(file).unwrap(), "start\nnew\nmore\nend\n");
}

#[test]
fn moving_portable_data_preserves_repo_and_language() {
    let source = Fixture::new();
    let destination = Fixture::new();
    let (mut git, lock, repo) = source.repository();
    git.settings.russian = true;
    git.settings.active = Some(git.store_path(&repo));
    git.save().unwrap();
    assert_eq!(
        fs::metadata(git.home.join("settings.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(Git::load(&source.0).is_err());
    drop(lock);
    fs::rename(git.home, destination.0.join(".guit")).unwrap();

    let (moved, _lock) = Git::load(&destination.0).unwrap();
    let restored = moved.absolute(&moved.settings.active.as_ref().unwrap());
    assert_eq!(moved.repo_root(&restored).unwrap(), restored);
    assert_eq!(moved.snapshot(&restored).unwrap().branch, "main");
    assert!(moved.settings.russian);
}
