//! Makes small audiobooks with known contents. Needs ffmpeg.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("audo-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path.canonicalize().unwrap())
    }

    pub fn path(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        path
    }

    pub fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
pub struct Make<'a> {
    pub seconds: f64,
    pub tags: &'a [(&'a str, &'a str)],
    /// Start in seconds, and title.
    pub chapters: &'a [(f64, &'a str)],
    pub cover: bool,
    /// Extra ffmpeg arguments, for the encoder.
    pub args: &'a [&'a str],
    /// Changes the sound, so two files differ.
    pub tone: u32,
}

impl Make<'_> {
    pub fn to(&self, path: &Path) {
        let seconds = if self.seconds == 0.0 { 5.0 } else { self.seconds };
        let mut meta = String::from(";FFMETADATA1\n");
        for (key, value) in self.tags {
            meta += &format!("{key}={value}\n");
        }
        // ffmpeg writes no chapters to Ogg and FLAC, and wrong ones to Opus, so spell them out there.
        let as_tags = ["ogg", "opus", "flac"].iter().any(|e| path.extension().unwrap() == *e);
        for (i, (start, title)) in self.chapters.iter().enumerate() {
            if as_tags {
                let (minutes, seconds) = ((start / 60.0) as u32, start % 60.0);
                meta += &format!("CHAPTER{:03}=00:{minutes:02}:{seconds:06.3}\nCHAPTER{:03}NAME={title}\n", i + 1, i + 1);
                continue;
            }
            let end = self.chapters.get(i + 1).map_or(seconds, |c| c.0);
            meta += &format!("[CHAPTER]\nTIMEBASE=1/1000\nSTART={}\nEND={}\ntitle={title}\n", start * 1000.0, end * 1000.0);
        }
        let meta_file = path.with_extension("meta");
        std::fs::write(&meta_file, meta).unwrap();
        let mut c = Command::new("ffmpeg");
        c.args(["-v", "error", "-y", "-f", "lavfi", "-i"]);
        // Tone and noise together, so a variable bitrate really varies.
        c.arg(format!("aevalsrc='sin({}*t)*0.4+(random(0)-0.5)*0.6*gt(mod(t,4),2)':s=44100:d={seconds}", 2000 + self.tone * 500));
        c.args(["-f", "ffmetadata", "-i"]).arg(&meta_file);
        if self.cover {
            c.args(["-f", "lavfi", "-i", "color=red:s=64x64:d=0.04:r=25"]);
            c.args(["-map", "2:v", "-c:v", "mjpeg", "-disposition:v", "attached_pic"]);
        }
        c.args(["-map", "0:a", "-map_metadata", "1", "-map_chapters", "1"]).args(self.args).arg(path);
        let out = c.output().expect("ffmpeg is needed to make test books");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        std::fs::remove_file(meta_file).unwrap();
    }
}
