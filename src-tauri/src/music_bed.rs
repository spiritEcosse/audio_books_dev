//! The music bed of an export: one track as long as the whole video, made before any clip is rendered, so a bad track
//! fails early. The silence at the track's ends is cut off; a short track repeats, each round crossfading into the
//! next; the result is brought to the chosen loudness with one static gain and faded in and out. The source file is
//! only read. Everything is written to a work folder that is removed when the `Bed` is dropped.
//!
//! Samples stay floating point all the way: a crossfade or a gain can pass full scale, which 16-bit samples would clip.
//! The mix of the export limits such peaks.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::error::AppError;
use crate::loudness;
use crate::music::Chosen;
use crate::video;

const SAMPLE_RATE: u32 = 48_000;
/// The longest overlap of two rounds of a repeated track.
const CROSSFADE_SECS: f64 = 3.0;
/// A short track overlaps by this fraction of itself at most, so most of each round is heard alone.
const MAX_OVERLAP_SHARE: f64 = 0.25;
/// Less than this left after trimming is not worth repeating.
const MIN_TRACK_SECS: f64 = 1.0;
const SILENCE_THRESHOLD: &str = "-60dB";
const FADE_IN_SECS: f64 = 2.0;
const FADE_OUT_SECS: f64 = 3.0;
const WORK_DIR: &str = "music-work";
const FLOAT: &str = "aformat=sample_fmts=flt";

/// The finished bed. Its files live as long as this value.
pub struct Bed {
    work: WorkDir,
}

impl Bed {
    pub fn path(&self) -> PathBuf {
        self.work.0.join("bed.wav")
    }
}

struct WorkDir(PathBuf);

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// How a track of `samples` fills `total` samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rounds {
    /// Samples two rounds share.
    overlap: u64,
    /// How many times the seamless repeating part follows the first round; none when the track is long enough.
    repeats: u64,
}

fn rounds(samples: u64, total: u64) -> Rounds {
    let overlap =
        ((samples as f64 * MAX_OVERLAP_SHARE) as u64).min(seconds_to_samples(CROSSFADE_SECS));
    if total <= samples {
        return Rounds {
            overlap,
            repeats: 0,
        };
    }
    let period = samples - overlap;
    Rounds {
        overlap,
        repeats: (total - period).div_ceil(period),
    }
}

fn seconds_to_samples(secs: f64) -> u64 {
    (secs * f64::from(SAMPLE_RATE)).round() as u64
}

/// Removes what an app closed in the middle of an export left under `parent`.
pub fn clear_leftovers(parent: &Path) {
    let _ = std::fs::remove_dir_all(parent.join(WORK_DIR));
}

/// Cuts the silence off both ends; the end is trimmed by reversing the whole track in memory.
fn trim_filter() -> String {
    let cut = format!(
        "silenceremove=start_periods=1:start_threshold={SILENCE_THRESHOLD},{FLOAT},areverse"
    );
    format!("aformat=channel_layouts=stereo,aresample={SAMPLE_RATE},{cut},{cut}")
}

/// One period of the endless repeat: the end of a round crossfading into the start of the next, then the rest of that
/// round up to where its own end begins. After the first round cut at the same place, copies of it join without a step.
fn repeat_graph(samples: u64, overlap: u64) -> String {
    let body_end = samples - overlap;
    format!(
        "[0:a]{FLOAT},asplit=3[t][h][b];\
         [t]atrim=start_sample={body_end},asetpts=PTS-STARTPTS[tail];\
         [h]atrim=end_sample={overlap}[head];\
         [b]atrim=start_sample={overlap}:end_sample={body_end},asetpts=PTS-STARTPTS[body];\
         [tail][head]acrossfade=ns={overlap}:c1=qsin:c2=qsin[seam];\
         [seam][body]concat=n=2:v=0:a=1[out]"
    )
}

/// The level and the fades of the whole bed.
fn finish_filter(total_secs: f64, gain_db: f64) -> String {
    let fade_in = FADE_IN_SECS.min(total_secs / 2.0);
    let fade_out = FADE_OUT_SECS.min(total_secs / 2.0);
    format!(
        "{FLOAT},atrim=end={total_secs:.3},volume={gain_db:.2}dB,afade=t=in:d={fade_in:.3},\
         afade=t=out:st={:.3}:d={fade_out:.3}",
        total_secs - fade_out
    )
}

fn args(parts: &[&str]) -> Vec<OsString> {
    parts.iter().map(OsString::from).collect()
}

fn run(
    ffmpeg: &Path,
    mut command: Vec<OsString>,
    output: &Path,
    cancel: &AtomicBool,
) -> Result<(), AppError> {
    command.extend(args(&["-c:a", "pcm_f32le"]));
    command.push(output.into());
    video::run_ffmpeg(ffmpeg, &command, cancel, |_| {})
}

fn build(
    ffmpeg: &Path,
    ffprobe: &Path,
    music: &Chosen,
    total_secs: f64,
    work: &Path,
    cancel: &AtomicBool,
) -> Result<(), AppError> {
    let trimmed = work.join("trimmed.wav");
    let mut command = args(&["-y", "-v", "error", "-i"]);
    command.push((&music.path).into());
    command.extend(args(&["-map", "0:a:0", "-af", &trim_filter()]));
    run(ffmpeg, command, &trimmed, cancel)?;

    // Nothing is left of a silent file, which ffprobe then cannot give a length.
    let secs = video::audio_seconds(ffprobe, &trimmed)
        .ok()
        .filter(|secs| *secs >= MIN_TRACK_SECS)
        .ok_or_else(|| AppError::new("it is silent or shorter than a second"))?;
    let gain = loudness::integrated(ffmpeg, &trimmed)?
        .map(|lufs| music.volume.target_lufs() - lufs)
        .ok_or_else(|| AppError::new("it is silent"))?;

    let samples = seconds_to_samples(secs);
    let Rounds { overlap, repeats } = rounds(samples, seconds_to_samples(total_secs));
    let finish = finish_filter(total_secs, gain);
    let mut command = args(&["-y", "-v", "error", "-i"]);
    command.push((&trimmed).into());
    if repeats == 0 {
        command.extend(args(&["-af", &finish]));
    } else {
        let unit = work.join("repeat.wav");
        let mut repeat = args(&["-y", "-v", "error", "-i"]);
        repeat.push((&trimmed).into());
        let graph = repeat_graph(samples, overlap);
        repeat.extend(args(&["-filter_complex", &graph, "-map", "[out]"]));
        run(ffmpeg, repeat, &unit, cancel)?;

        command.extend(args(&["-stream_loop", &(repeats - 1).to_string(), "-i"]));
        command.push(unit.into());
        let graph = format!(
            "[0:a]atrim=end_sample={}[first];[first][1:a]concat=n=2:v=0:a=1,{finish}[out]",
            samples - overlap
        );
        command.extend(args(&["-filter_complex", &graph, "-map", "[out]"]));
    }
    run(ffmpeg, command, &work.join("bed.wav"), cancel)
}

/// Makes the bed for a video of `total_secs` in a folder under `parent`. Blocking.
///
/// # Errors
///
/// When the track cannot be read or holds no sound, or with the cancelled error once `cancel` is set.
pub fn prepare(
    ffmpeg: &Path,
    ffprobe: &Path,
    music: &Chosen,
    total_secs: f64,
    parent: &Path,
    cancel: &AtomicBool,
) -> Result<Bed, AppError> {
    let work = WorkDir(parent.join(WORK_DIR));
    clear_leftovers(parent);
    std::fs::create_dir_all(&work.0)
        .map_err(|e| AppError::new(format!("cannot create {}: {e}", work.0.display())))?;
    build(ffmpeg, ffprobe, music, total_secs, &work.0, cancel).map_err(|error| {
        if video::was_cancelled(&error) {
            error
        } else {
            AppError::new(format!(
                "cannot use the music track «{}»: {error}. Choose another one or switch the music off in the settings",
                music.name
            ))
        }
    })?;
    Ok(Bed { work })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: u64 = SAMPLE_RATE as u64;

    #[test]
    fn a_long_track_is_not_repeated() {
        assert_eq!(rounds(60 * SECOND, 60 * SECOND).repeats, 0);
        assert_eq!(rounds(60 * SECOND, 10 * SECOND).repeats, 0);
    }

    #[test]
    fn a_short_track_repeats_until_it_covers_the_video() {
        for (track, total) in [(20, 100), (20, 21), (4, 600), (1, 30)] {
            let (samples, total) = (track * SECOND, total * SECOND);
            let Rounds { overlap, repeats } = rounds(samples, total);
            let period = samples - overlap;
            assert!(period + repeats * period >= total, "{track} {total}");
            assert!(repeats * period < total, "{track} {total}");
        }
    }

    #[test]
    fn rounds_overlap_three_seconds_but_never_more_than_a_quarter_of_the_track() {
        assert_eq!(rounds(60 * SECOND, 90 * SECOND).overlap, 3 * SECOND);
        assert_eq!(rounds(4 * SECOND, 90 * SECOND).overlap, SECOND);
    }

    #[test]
    fn the_bed_fades_in_and_out_and_a_very_short_video_halves_the_fades() {
        assert_eq!(
            finish_filter(60.0, -12.5),
            "aformat=sample_fmts=flt,atrim=end=60.000,volume=-12.50dB,afade=t=in:d=2.000,afade=t=out:st=57.000:d=3.000"
        );
        assert!(finish_filter(3.0, 0.0).ends_with("afade=t=out:st=1.500:d=1.500"));
    }

    /// The highest sample of a file in dBFS. `astats`, unlike `volumedetect`, sees past full scale.
    fn peak_db(ffmpeg: &Path, file: &Path) -> f64 {
        let output = std::process::Command::new(ffmpeg)
            .args(["-nostdin", "-i"])
            .arg(file)
            .args(["-af", "astats", "-f", "null", "-"])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stderr);
        let (_, rest) = log.rsplit_once("Peak level dB: ").unwrap();
        rest.split_whitespace().next().unwrap().parse().unwrap()
    }

    /// Needs ffmpeg and ffprobe: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn peaks_past_full_scale_are_not_clipped_in_the_music_bed() {
        let ffmpeg = video::find_tool("ffmpeg").unwrap();
        let ffprobe = video::find_tool("ffprobe").unwrap();
        let dir = std::env::temp_dir().join(format!("audiobooks-bed-peaks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cancel = AtomicBool::new(false);
        // 16-bit files, as a user's track may be.
        let make = |source: &str, name: &str| {
            let path = dir.join(name);
            let mut command = args(&["-y", "-v", "error", "-f", "lavfi", "-i", source]);
            command.push((&path).into());
            video::run_ffmpeg(&ffmpeg, &command, &cancel, |_| {}).unwrap();
            path
        };

        // The two rounds of this tone are in phase, so their equal power crossfade rises by about 3 dB.
        let loud = make("aevalsrc=0.98*sin(2*PI*440*t):s=48000:d=4", "loud.wav");
        let unit = dir.join("unit.wav");
        let mut command = args(&["-y", "-v", "error", "-i"]);
        command.push((&loud).into());
        let graph = repeat_graph(4 * SECOND, SECOND);
        command.extend(args(&["-filter_complex", &graph, "-map", "[out]"]));
        run(&ffmpeg, command, &unit, &cancel).unwrap();
        let peak = peak_db(&ffmpeg, &unit);
        assert!(peak > 2.0, "{peak}");

        // Rare full-scale clicks over a faint tone: quiet overall, so the gain is positive.
        let clicks = make(
            "aevalsrc=if(lt(mod(t\\,1)\\,0.0001)\\,0.98\\,0.003*sin(2*PI*440*t)):s=48000:d=8",
            "clicks.wav",
        );
        let music = Chosen {
            path: clicks,
            name: "clicks".to_owned(),
            volume: crate::music::Volume::Loud,
        };
        let bed = prepare(&ffmpeg, &ffprobe, &music, 20.0, &dir, &cancel).unwrap();
        let peak = peak_db(&ffmpeg, &bed.path());
        assert!(peak > 1.0, "{peak}");
        drop(bed);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
