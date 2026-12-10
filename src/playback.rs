use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command as ProcessCommand, Stdio},
    sync::mpsc::{self, Receiver, SyncSender, TrySendError},
    thread,
    time::{Duration, Instant},
};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    model::{Profile, Subscription, Video},
    process::OwnedChild,
    theme::Theme,
};

const MESSAGE_LIMIT: usize = 16 * 1024 * 1024;
const ITEM_LIMIT: usize = 20_000;
const TEXT_LIMIT: usize = 64 * 1024;
const QUEUE_LIMIT: usize = 4;

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    pub video: Video,
    pub videos: Vec<Video>,
    pub subscriptions: Vec<Subscription>,
    pub profile: Profile,
    pub theme: Theme,
    pub cookies: crate::stream::CookieSource,
    #[serde(default)]
    pub remember_connected_cookies: bool,
}

impl Snapshot {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.videos.len() <= ITEM_LIMIT && self.subscriptions.len() <= ITEM_LIMIT,
            "Playback snapshot has too many items"
        );
        validate_video(&self.video)?;
        for video in &self.videos {
            validate_video(video)?;
        }
        for subscription in &self.subscriptions {
            validate_channel(&subscription.channel_id)?;
            validate_text(&subscription.title)?;
            validate_text(&subscription.description)?;
            validate_optional_text(&subscription.thumbnail_url)?;
        }
        validate_text(&self.profile.name)?;
        validate_optional_text(&self.profile.photo_url)?;
        if let crate::stream::CookieSource::File(path) = &self.cookies {
            ensure!(
                path.as_os_str().len() <= TEXT_LIMIT,
                "Playback cookie path is too long"
            );
            ensure!(
                !path.as_os_str().is_empty(),
                "Playback cookie path is empty"
            );
        }
        Ok(())
    }
}

fn validate_channel(id: &str) -> Result<()> {
    ensure!(
        id.len() <= 128 && crate::model::valid_channel_id(id),
        "Invalid playback channel ID"
    );
    Ok(())
}

fn validate_video(video: &Video) -> Result<()> {
    crate::model::validate_video_id(&video.video_id)?;
    if !video.channel_id.is_empty() {
        validate_channel(&video.channel_id)?;
    }
    validate_text(&video.title)?;
    validate_text(&video.channel_title)?;
    validate_optional_text(&video.thumbnail_url)
}

fn validate_text(value: &str) -> Result<()> {
    ensure!(
        value.len() <= TEXT_LIMIT && !value.contains('\0'),
        "Invalid playback text"
    );
    Ok(())
}

fn validate_optional_text(value: &Option<String>) -> Result<()> {
    if let Some(value) = value {
        validate_text(value)?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
#[allow(clippy::large_enum_variant)] // the protocol requires Open(Snapshot).
pub(crate) enum Command {
    Open(Snapshot),
    Close,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) enum Action {
    Ready,
    Refresh,
    Settings,
    Logout,
    Error(String),
}

// send never waits for pipe I/O or queue space on the UI thread.
#[derive(Clone)]
pub(crate) struct Sender<T>(SyncSender<T>);

impl<T> Sender<T> {
    pub(crate) fn send(&self, value: T) -> std::result::Result<(), TrySendError<T>> {
        self.0.try_send(value)
    }
}

pub(crate) struct Client {
    pub snapshot: Snapshot,
    pub commands: Receiver<Command>,
    pub actions: Sender<Action>,
}

pub(crate) struct Host {
    child: Option<OwnedChild>,
    commands: SyncSender<Command>,
    actions: Receiver<Action>,
}

impl Host {
    pub(crate) fn spawn(snapshot: Snapshot, ctx: &egui::Context) -> Result<Self> {
        check_command(&Command::Open(snapshot.clone()))?;
        let mut command = ProcessCommand::new(std::env::current_exe()?);
        command
            .arg("--player")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        let mut child = OwnedChild::spawn(&mut command)?;
        let mut input = child
            .child
            .stdin
            .take()
            .context("Missing player input pipe")?;
        let output = child
            .child
            .stdout
            .take()
            .context("Missing player output pipe")?;
        let (commands, command_rx) = mpsc::sync_channel(QUEUE_LIMIT);
        let (actions, action_rx) = mpsc::sync_channel(32);
        commands
            .try_send(Command::Open(snapshot))
            .map_err(|_| anyhow!("Cannot queue player startup"))?;
        let writer_actions = actions.clone();
        let writer_ctx = ctx.clone();
        thread::Builder::new()
            .name("player-input".into())
            .spawn(move || {
                for command in command_rx {
                    let close = matches!(command, Command::Close);
                    if write_message(&mut input, &command).is_err() {
                        let _ = writer_actions
                            .try_send(Action::Error("Player input pipe closed".into()));
                        writer_ctx.request_repaint();
                        break;
                    }
                    if close {
                        break;
                    }
                }
            })?;
        let ctx = ctx.clone();
        let close_commands = commands.clone();
        thread::Builder::new()
            .name("player-actions".into())
            .spawn(move || {
                let mut output = BufReader::new(output);
                loop {
                    let action = match read_message::<Action>(&mut output) {
                        Ok(Some(action)) if validate_action(&action).is_ok() => action,
                        Ok(None) => break,
                        _ => {
                            let _ = actions.send(Action::Error("Invalid player response".into()));
                            ctx.request_repaint();
                            break;
                        }
                    };
                    // only workers wait for queue capacity; account actions must not be dropped.
                    if actions.send(action).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
                let _ = close_commands.try_send(Command::Close);
                ctx.request_repaint();
            })?;
        Ok(Self {
            child: Some(child),
            commands,
            actions: action_rx,
        })
    }

    pub(crate) fn open(&mut self, snapshot: Snapshot) -> Result<()> {
        let command = Command::Open(snapshot);
        check_command(&command)?;
        self.commands
            .try_send(command)
            .map_err(|error| match error {
                TrySendError::Full(_) => anyhow!("Player command queue is full; retry playback"),
                TrySendError::Disconnected(_) => anyhow!("Player has closed"),
            })
    }

    pub(crate) fn poll(&mut self) -> Vec<Action> {
        self.actions.try_iter().take(32).collect()
    }

    pub(crate) fn shutdown(&mut self) {
        let _ = self.commands.try_send(Command::Close);
        if let Some(child) = self.child.take() {
            reap(child);
        }
    }

    pub(crate) fn is_running(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|child| matches!(child.child.try_wait(), Ok(None)))
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.commands.try_send(Command::Close);
        if let Some(child) = self.child.take() {
            // grace and forced cleanup run outside the UI thread.
            thread::spawn(move || reap(child));
        }
    }
}

fn reap(mut child: OwnedChild) {
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if !matches!(child.child.try_wait(), Ok(None)) {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = child.terminate();
}

pub(crate) fn read_startup() -> Result<Client> {
    let mut input = BufReader::new(std::io::stdin());
    let snapshot = match read_message::<Command>(&mut input)? {
        Some(Command::Open(snapshot)) => {
            snapshot.validate()?;
            snapshot
        }
        _ => bail!("Player startup requires an Open message"),
    };
    let (commands, command_rx) = mpsc::sync_channel(QUEUE_LIMIT);
    let (actions, action_rx) = mpsc::sync_channel::<Action>(32);
    thread::Builder::new()
        .name("player-commands".into())
        .spawn(move || loop {
            let command = match read_message::<Command>(&mut input) {
                Ok(Some(command)) if check_command(&command).is_ok() => command,
                _ => Command::Close,
            };
            let close = matches!(command, Command::Close);
            if commands.send(command).is_err() || close {
                break;
            }
        })?;
    thread::Builder::new()
        .name("player-output".into())
        .spawn(move || {
            let mut output = std::io::stdout().lock();
            for action in action_rx {
                if validate_action(&action).is_err() || write_message(&mut output, &action).is_err()
                {
                    break;
                }
            }
        })?;
    Ok(Client {
        snapshot,
        commands: command_rx,
        actions: Sender(actions),
    })
}

fn validate_action(action: &Action) -> Result<()> {
    if let Action::Error(message) = action {
        validate_text(message)?;
    }
    Ok(())
}

fn check_command(command: &Command) -> Result<()> {
    if let Command::Open(snapshot) = command {
        snapshot.validate()?;
    }
    let size = serde_json::to_vec(command)?.len();
    ensure!(size < MESSAGE_LIMIT, "Playback message is too large");
    Ok(())
}

fn write_message(writer: &mut impl Write, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() < MESSAGE_LIMIT, "Playback message is too large");
    writer.write_all(&bytes)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

fn read_message<T: DeserializeOwned>(reader: &mut impl BufRead) -> Result<Option<T>> {
    let mut bytes = Vec::new();
    let count = reader
        .take(MESSAGE_LIMIT as u64 + 1)
        .read_until(b'\n', &mut bytes)?;
    if count == 0 {
        return Ok(None);
    }
    ensure!(
        count <= MESSAGE_LIMIT && bytes.last() == Some(&b'\n'),
        "Invalid playback message framing"
    );
    Ok(Some(serde_json::from_slice(&bytes)?))
}

#[cfg(test)]
pub(crate) fn test_client(snapshot: Snapshot) -> (Client, Receiver<Action>, SyncSender<Command>) {
    let (commands, command_rx) = mpsc::sync_channel(QUEUE_LIMIT);
    let (actions, action_rx) = mpsc::sync_channel(32);
    (
        Client {
            snapshot,
            commands: command_rx,
            actions: Sender(actions),
        },
        action_rx,
        commands,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn snapshot() -> Snapshot {
        let video: Video = serde_json::from_value(serde_json::json!({
            "video_id": "abcdefghijk", "title": "synthetic", "channel_title": "channel",
            "published_at": "2025-01-01T00:00:00Z", "thumbnail_url": null
        }))
        .unwrap();
        Snapshot {
            video: video.clone(),
            videos: vec![video],
            subscriptions: vec![],
            profile: Profile::default(),
            theme: Theme::default(),
            cookies: crate::stream::CookieSource::None,
            remember_connected_cookies: false,
        }
    }

    #[test]
    fn legacy_snapshot_roundtrip_and_id_validation() {
        let mut snapshot = snapshot();
        let mut bytes = Vec::new();
        write_message(&mut bytes, &Command::Open(snapshot.clone())).unwrap();
        let command: Command = read_message(&mut Cursor::new(bytes)).unwrap().unwrap();
        check_command(&command).unwrap();
        snapshot.video.video_id = "../invalid".into();
        assert!(snapshot.validate().is_err());
        snapshot = self::snapshot();
        snapshot.videos[0].channel_id = "bad/channel".into();
        assert!(snapshot.validate().is_err());
        snapshot = self::snapshot();
        snapshot.video.title = "x".repeat(TEXT_LIMIT + 1);
        assert!(snapshot.validate().is_err());
    }

    #[test]
    fn protocol_rejects_truncation_unknown_messages_and_oversize() {
        for bytes in [b"\"Close\"".as_slice(), b"\"Unknown\"\n", b"{bad}\n"] {
            assert!(read_message::<Command>(&mut Cursor::new(bytes)).is_err());
        }
        assert!(read_message::<Command>(&mut Cursor::new(vec![b'x'; MESSAGE_LIMIT + 1])).is_err());
        assert!(read_message::<Command>(&mut Cursor::new(b""))
            .unwrap()
            .is_none());
        let mut reader = Cursor::new(b"\"Ready\"\n\"Refresh\"\n");
        assert_eq!(
            read_message::<Action>(&mut reader).unwrap(),
            Some(Action::Ready)
        );
        assert_eq!(
            read_message::<Action>(&mut reader).unwrap(),
            Some(Action::Refresh)
        );
    }

    #[test]
    fn ui_sender_never_waits_for_capacity() {
        let (tx, _rx) = mpsc::sync_channel(1);
        let sender = Sender(tx);
        sender.send(Action::Ready).unwrap();
        assert!(matches!(
            sender.send(Action::Refresh),
            Err(TrySendError::Full(_))
        ));
    }
}
