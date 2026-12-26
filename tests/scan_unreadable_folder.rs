//! A music folder that cannot be read (e.g. a NAS that is away) must not cost the
//! library its songs, which would take favorites and play history with them.

use ferrotune::{
    config::{DatabaseBackend, DatabaseConfig},
    db::{self, repo, Database},
    scanner::{scan_library, scan_specific_files},
};
use std::path::{Path, PathBuf};

/// A second of silence; `seed` keeps the files' hashes apart.
fn write_wav(path: &Path, seed: u8) {
    let mut data = vec![0u8; 16_000];
    data[0] = seed;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&8_000u32.to_le_bytes());
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, wav).unwrap();
}

struct Library {
    root: PathBuf,
    music: PathBuf,
    database: Database,
    folder_id: i64,
}

impl Library {
    /// Two scanned songs: `a/one.wav` and `b/two.wav`.
    async fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "ferrotune-{name}-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ));
        let music = root.join("music");
        write_wav(&music.join("a/one.wav"), 1);
        write_wav(&music.join("b/two.wav"), 2);
        let database = db::create_pool(&DatabaseConfig {
            backend: DatabaseBackend::Sqlite,
            path: root.join("ferrotune.db"),
            url: None,
        })
        .await
        .unwrap();
        let folder_id =
            repo::users::create_music_folder(&database, "Music", &music.to_string_lossy())
                .await
                .unwrap();
        let library = Self {
            root,
            music,
            database,
            folder_id,
        };
        library.scan().await;
        assert_eq!(library.songs().await, ["a/one.wav", "b/two.wav"]);
        library
    }

    async fn scan(&self) {
        scan_library(&self.database, false, None, false, false)
            .await
            .unwrap();
    }

    async fn songs(&self) -> Vec<String> {
        let mut paths: Vec<String> = repo::scanner::list_existing_song_paths_for_folder(
            self.database.conn(),
            self.folder_id,
        )
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.file_path)
        .collect();
        paths.sort();
        paths
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn a_scan_keeps_the_songs_of_a_folder_that_is_gone() {
    let library = Library::new("scan-gone").await;
    let away = library.root.join("away");

    std::fs::rename(&library.music, &away).unwrap();
    library.scan().await;
    assert_eq!(library.songs().await, ["a/one.wav", "b/two.wav"]);
    let folders = repo::users::get_music_folders(&library.database)
        .await
        .unwrap();
    assert!(folders[0].scan_error.is_some(), "the error stays visible");

    // Back again: files that are really deleted still go.
    std::fs::rename(&away, &library.music).unwrap();
    std::fs::remove_file(library.music.join("a/one.wav")).unwrap();
    library.scan().await;
    assert_eq!(library.songs().await, ["b/two.wav"]);
}

#[tokio::test]
async fn a_file_scan_keeps_songs_while_the_folder_is_gone() {
    let library = Library::new("files-gone").await;
    let away = library.root.join("away");
    let one = library.music.join("a/one.wav");

    std::fs::rename(&library.music, &away).unwrap();
    scan_specific_files(&library.database, library.folder_id, vec![one.clone()])
        .await
        .unwrap();
    assert_eq!(library.songs().await, ["a/one.wav", "b/two.wav"]);

    std::fs::rename(&away, &library.music).unwrap();
    std::fs::remove_file(&one).unwrap();
    scan_specific_files(&library.database, library.folder_id, vec![one])
        .await
        .unwrap();
    assert_eq!(library.songs().await, ["b/two.wav"]);
}

#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_subfolder_keeps_only_its_own_songs() {
    use std::os::unix::fs::PermissionsExt;

    let library = Library::new("scan-subfolder").await;
    let locked = library.music.join("a");
    let set_mode = |mode| {
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode)).unwrap();
    };

    set_mode(0o000);
    if std::fs::read_dir(&locked).is_ok() {
        set_mode(0o755);
        eprintln!("Skipping: running as root, which ignores file permissions");
        return;
    }
    std::fs::remove_file(library.music.join("b/two.wav")).unwrap();
    library.scan().await;
    set_mode(0o755);
    assert_eq!(library.songs().await, ["a/one.wav"]);
}
