//! `scripts/store-backup.sh` keeps the newest three local backups.
//!
//! `docs/operations.md`, "Local backups", gives the rule. Operator choice of
//! 2026-12-23. The tests use small files in a temporary folder.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use sha2::{Digest, Sha256};

const NEW: &str = "stophammer-20261223T100000Z.db";
const SUFFIXES: [&str; 3] = ["", "-wal", "-shm"];

fn backup_name(day: u8) -> String {
    format!("stophammer-202612{day:02}T100000Z.db")
}

fn write_backup(dir: &Path, name: &str) {
    for suffix in SUFFIXES {
        std::fs::write(dir.join(format!("{name}{suffix}")), name).expect("write backup");
    }
}

/// The names of the files in the folder and in `keep/`, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read folder") {
        let entry = entry.expect("entry");
        let name = entry.file_name().into_string().expect("name");
        if entry.path().is_dir() {
            names.extend(
                files(&entry.path())
                    .iter()
                    .map(|inner| format!("{name}/{inner}")),
            );
        } else {
            names.push(name);
        }
    }
    names.sort();
    names
}

fn with_side_files(names: &[String]) -> Vec<String> {
    let mut all: Vec<String> = names
        .iter()
        .flat_map(|name| SUFFIXES.map(|suffix| format!("{name}{suffix}")))
        .collect();
    all.sort();
    all
}

/// Downloads the backup [`NEW`] and runs the script. `content` is the content
/// that the sums name.
fn store(dir: &Path, content: &str) -> Output {
    let download = dir.join("incoming");
    std::fs::create_dir(&download).expect("download folder");
    write_backup(&download, NEW);
    let sum = hex::encode(Sha256::digest(content));
    let sums = SUFFIXES
        .map(|suffix| format!("{sum}  {NEW}{suffix}\n"))
        .concat();
    run(dir, &download, &sums)
}

fn run(dir: &Path, download: &Path, sums: &str) -> Output {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/store-backup.sh");
    let mut child = Command::new("bash")
        .arg(script)
        .args([dir, download])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the script");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(sums.as_bytes())
        .expect("write sums");
    child.wait_with_output().expect("run the script")
}

#[test]
fn the_newest_three_backups_stay() {
    // The days of the earlier backups, and the days that the script deletes.
    let cases: [(&[u8], &[u8]); 4] = [
        (&[], &[]),
        (&[20], &[]),
        (&[20, 21], &[]),
        (&[21, 9, 20, 14], &[9, 14]),
    ];
    for (earlier, deleted) in cases {
        let dir = tempfile::tempdir().expect("temp folder");
        for day in earlier {
            write_backup(dir.path(), &backup_name(*day));
        }

        let output = store(dir.path(), NEW);

        assert!(output.status.success(), "{output:?}");
        let mut expected: Vec<String> = earlier
            .iter()
            .filter(|day| !deleted.contains(day))
            .map(|day| backup_name(*day))
            .collect();
        expected.push(NEW.to_string());
        assert_eq!(
            files(dir.path()),
            with_side_files(&expected),
            "after the backups of the days {earlier:?}"
        );
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        let shown: Vec<&str> = text
            .lines()
            .filter_map(|line| line.strip_prefix("Deleting old backup "))
            .collect();
        let names: Vec<String> = deleted.iter().map(|day| backup_name(*day)).collect();
        assert_eq!(shown, names, "the output shows each deleted backup");
    }
}

#[test]
fn a_marked_backup_and_a_different_name_stay_and_do_not_count() {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::create_dir(dir.path().join("keep")).expect("keep folder");
    write_backup(&dir.path().join("keep"), &backup_name(1));
    let different = [
        "stophammer-20261201.db",
        "stophammer-20261201T100000Z.db.bak",
        "stophammer-20261201T100000Z-copy.db",
        "my-stophammer-20261201T100000Z.db",
        "list.txt",
    ];
    for name in different {
        std::fs::write(dir.path().join(name), name).expect("write file");
    }
    for day in [19, 20, 21] {
        write_backup(dir.path(), &backup_name(day));
    }

    let output = store(dir.path(), NEW);

    assert!(output.status.success(), "{output:?}");
    let mut expected = with_side_files(&[backup_name(20), backup_name(21), NEW.to_string()]);
    expected.extend(different.map(ToString::to_string));
    expected.extend(
        with_side_files(&[backup_name(1)])
            .iter()
            .map(|name| format!("keep/{name}")),
    );
    expected.sort();
    assert_eq!(files(dir.path()), expected);
}

#[test]
fn a_failed_check_deletes_nothing() {
    let dir = tempfile::tempdir().expect("temp folder");
    let days = [18, 19, 20, 21];
    for day in days {
        write_backup(dir.path(), &backup_name(day));
    }
    let mut expected = with_side_files(&days.map(backup_name));
    expected.extend(
        with_side_files(&[NEW.to_string()])
            .iter()
            .map(|name| format!("incoming/{name}")),
    );
    expected.sort();

    // The sums name a different content.
    let output = store(dir.path(), "a different content");
    assert!(!output.status.success(), "{output:?}");
    assert_eq!(files(dir.path()), expected, "a wrong sum");

    // The remote command gave no sums.
    let output = run(dir.path(), &dir.path().join("incoming"), "");
    assert!(!output.status.success(), "{output:?}");
    assert_eq!(files(dir.path()), expected, "no sums");
}
