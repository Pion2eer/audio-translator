//! Reads translations aloud with the voices installed in Windows.

use std::sync::mpsc::{channel, Sender};

use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlaybackState, MediaPlayer};
use windows::Media::SpeechSynthesis::SpeechSynthesizer;

pub struct Say {
    pub lang: String,
    pub text: String,
    pub rate: f32,
}

pub struct Voice {
    tx: Sender<Say>,
}

/// Languages that have a voice here ("ru", "en", ...).
pub fn languages() -> Vec<String> {
    let mut v: Vec<String> = SpeechSynthesizer::AllVoices().map(|l| l.into_iter().filter_map(|x| x.Language().ok()).map(|l| l.to_string().split('-').next().unwrap_or_default().to_lowercase()).collect()).unwrap_or_default();
    v.sort();
    v.dedup();
    v
}

impl Voice {
    /// `speaking(true)` before each phrase is played, `speaking(false)` when the queue is empty.
    pub fn start(speaking: impl Fn(bool) + Send + 'static) -> Voice {
        let (tx, rx) = channel::<Say>();
        std::thread::Builder::new()
            .name("voice".into())
            .spawn(move || {
                crate::audio::init_com();
                while let Ok(mut s) = rx.recv() {
                    loop {
                        if let Err(e) = say(&s, &speaking) {
                            log::warn!(target: "translator::voice", "{}: {e}", s.lang);
                        }
                        // far behind the speaker: only the newest phrases are worth reading
                        let mut rest: Vec<Say> = rx.try_iter().collect();
                        if rest.is_empty() {
                            break;
                        }
                        s = rest.pop().expect("phrase");
                        if let Some(prev) = rest.pop().filter(|p| p.lang == s.lang) {
                            s.text = format!("{} {}", prev.text, s.text);
                        }
                    }
                    speaking(false);
                }
            })
            .expect("thread");
        Voice { tx }
    }

    pub fn say(&self, s: Say) {
        let _ = self.tx.send(s);
    }
}

fn say(s: &Say, speaking: &impl Fn(bool)) -> windows::core::Result<()> {
    let base = s.lang.split('-').next().unwrap_or_default();
    let voice = SpeechSynthesizer::AllVoices()?.into_iter().find(|v| v.Language().is_ok_and(|l| l.to_string().to_lowercase().split('-').next() == Some(base)));
    let Some(voice) = voice else { return Ok(()) };
    let synth = SpeechSynthesizer::new()?;
    synth.SetVoice(&voice)?;
    synth.Options()?.SetSpeakingRate(s.rate as f64)?;
    let stream = synth.SynthesizeTextToStreamAsync(&HSTRING::from(&s.text))?.join()?;
    let kind = stream.ContentType()?;
    let player = MediaPlayer::new()?;
    player.CommandManager()?.SetIsEnabled(false)?; // not a song: keep the media keys to themselves
    player.SetSource(&MediaSource::CreateFromStream(&stream, &kind)?)?;
    speaking(true);
    player.Play()?;
    let session = player.PlaybackSession()?;
    let (start, mut began) = (Instant::now(), false);
    while start.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(40));
        let playing = session.PlaybackState()? == MediaPlaybackState::Playing;
        let end = session.NaturalDuration()?.Duration;
        if (began && !playing) || (end > 0 && session.Position()?.Duration >= end) || (!began && start.elapsed() > Duration::from_secs(4)) {
            break;
        }
        began |= playing;
    }
    player.Close()
}

/// Is the current network paid by the megabyte?
pub fn metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let cost = || NetworkInformation::GetInternetConnectionProfile()?.GetConnectionCost()?.NetworkCostType();
    cost().is_ok_and(|c| c == NetworkCostType::Fixed || c == NetworkCostType::Variable)
}

