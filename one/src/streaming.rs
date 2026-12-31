//! Encodage des enregistrements par ffmpeg : extrait de `streaming.rs` de RT One.

use serde::{Deserialize, Serialize};
use std::io::Write;
pub use crate::ffmpeg::{ffmpeg_cmd, resolve_ffmpeg};
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc::{channel, Sender};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    Mp3,
    OggVorbis,
    Opus,
    Aac,
    Flac,
    Wav,
}

impl Codec {
    pub const ALL: [Codec; 6] = [Codec::Mp3, Codec::OggVorbis, Codec::Opus, Codec::Aac, Codec::Flac, Codec::Wav];
    pub fn label(&self) -> &'static str {
        match self {
            Codec::Mp3 => "MP3",
            Codec::OggVorbis => "OGG Vorbis",
            Codec::Opus => "Opus",
            Codec::Aac => "AAC",
            Codec::Flac => "FLAC",
            Codec::Wav => "WAV",
        }
    }
    pub fn ext(&self) -> &'static str {
        match self {
            Codec::Mp3 => "mp3",
            Codec::OggVorbis => "ogg",
            Codec::Opus => "opus",
            Codec::Aac => "aac",
            Codec::Flac => "flac",
            Codec::Wav => "wav",
        }
    }
    pub fn lossless(&self) -> bool {
        matches!(self, Codec::Flac | Codec::Wav)
    }
    fn content_type(&self) -> &'static str {
        match self {
            Codec::Mp3 => "audio/mpeg",
            Codec::OggVorbis | Codec::Opus | Codec::Flac => "application/ogg",
            Codec::Aac => "audio/aac",
            Codec::Wav => "audio/wav",
        }
    }
    /// Nom de son encodeur dans ffmpeg.
    pub fn encoder(&self) -> String {
        self.ffmpeg_args(0, false)[1].clone()
    }
    /// arguments ffmpeg (codec + conteneur)
    fn ffmpeg_args(&self, bitrate: u32, for_stream: bool) -> Vec<String> {
        let br = format!("{}k", bitrate);
        let v: Vec<&str> = match self {
            Codec::Mp3 => vec!["-c:a", "libmp3lame", "-b:a", &br, "-f", "mp3"],
            Codec::OggVorbis => vec!["-c:a", "libvorbis", "-b:a", &br, "-f", "ogg"],
            Codec::Opus => vec!["-c:a", "libopus", "-b:a", &br, "-f", "ogg"],
            Codec::Aac => vec!["-c:a", "aac", "-b:a", &br, "-f", "adts"],
            Codec::Flac => {
                if for_stream {
                    vec!["-c:a", "flac", "-f", "ogg"]
                } else {
                    vec!["-c:a", "flac", "-f", "flac"]
                }
            }
            Codec::Wav => vec!["-c:a", "pcm_s16le", "-f", "wav"],
        };
        v.into_iter().map(String::from).collect()
    }
}

fn to_bytes(v: &[i16], gain: f32, in_ch: u16, mono: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 2);
    if mono && in_ch > 1 {
        for frame in v.chunks(in_ch as usize) {
            let s: i32 = frame.iter().map(|x| *x as i32).sum::<i32>() / frame.len() as i32;
            let s = ((s as f32) * gain).clamp(-32768.0, 32767.0) as i16;
            out.extend_from_slice(&s.to_le_bytes());
        }
    } else {
        for s in v {
            let s = ((*s as f32) * gain).clamp(-32768.0, 32767.0) as i16;
            out.extend_from_slice(&s.to_le_bytes());
        }
    }
    out
}

/// Codecs de l'enregistreur : tous ceux que le programme sait relire à l'antenne.
pub const REC_CODECS: [Codec; 5] = [Codec::Wav, Codec::Mp3, Codec::OggVorbis, Codec::Aac, Codec::Flac];

/// Entrée des échantillons d'un fichier en cours d'encodage, et tâche qui l'écrit.
pub type FileEncoder = (Sender<Vec<i16>>, std::thread::JoinHandle<Result<(), String>>);

/// Encode un fichier au fil de l'enregistrement. Fermer le canal termine le fichier.
pub fn file_encoder(ffmpeg: &str, codec: Codec, bitrate: u32, rate: u32, ch: u16, path: &Path) -> Result<FileEncoder, String> {
    let Some(ffmpeg_path) = resolve_ffmpeg(ffmpeg) else {
        return Err(t!("ffmpeg introuvable").into());
    };
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "s16le"].map(String::from).to_vec();
    args.extend(["-ar".into(), rate.to_string(), "-ac".into(), ch.to_string(), "-i".into(), "pipe:0".into()]);
    args.extend(["-ac".into(), ch.min(2).to_string()]);
    args.extend(codec.ffmpeg_args(bitrate, false));
    args.push(path.to_string_lossy().to_string());
    let mut child = ffmpeg_cmd(&ffmpeg_path)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| tf!("ffmpeg : {e}"))?;
    let mut stdin = child.stdin.take().ok_or_else(|| t!("ffmpeg : entrée fermée").to_string())?;
    let (tx, rx) = channel::<Vec<i16>>();
    let task = std::thread::spawn(move || {
        // À la première erreur, la tâche se termine : l'enregistreur le voit et prévient aussitôt.
        let res = rx.into_iter().try_for_each(|v| stdin.write_all(&to_bytes(&v, 1.0, ch, false)).map_err(|e| tf!("ffmpeg : {e}")));
        drop(stdin);
        let status = child.wait().map_err(|e| tf!("ffmpeg : {e}"))?;
        res?;
        if status.success() {
            Ok(())
        } else {
            Err(t!("ffmpeg n'a pas pu écrire le fichier").into())
        }
    });
    Ok((tx, task))
}
