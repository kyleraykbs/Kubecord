//! Stage channels: who speaks, who listens, hands raised, and moderators who
//! start the stage and move people, as the desktop's `stage.rs` (what each
//! request means is said there). In the audience the microphone stays off.

use kc_state::{Channel, ChannelType, State, permissions};
use serde::{Deserialize, Serialize};

use super::*;

/// What a stage moderator needs, all three.
const MODERATOR: u64 = permissions::MANAGE_CHANNELS | permissions::MUTE_MEMBERS | permissions::MOVE_MEMBERS;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(super) enum Request {
    /// Our own place: speaking or not, and the hand up or down.
    StageSelf { channel: Snowflake, listen: Option<bool>, hand: Option<bool> },
    /// Someone else's, by a moderator.
    StageSpeaker { channel: Snowflake, user: Snowflake, listen: bool },
    StartStage { channel: Snowflake, topic: String, notify: bool },
    StageTopic { channel: Snowflake, topic: String },
    EndStage { channel: Snowflake },
}

#[derive(Debug, Serialize)]
pub(super) struct Stage {
    /// None: nothing is live.
    topic: Option<String>,
    moderator: bool,
}

pub(super) fn stage(state: &State, channel: &Channel) -> Option<Stage> {
    (channel.kind == ChannelType::GuildStageVoice).then(|| Stage {
        topic: state.stage_instance(channel.id).map(|stage| stage.topic.clone()),
        moderator: state.permissions_in(channel.id) & MODERATOR == MODERATOR,
    })
}

/// Whether the account listens in the stage it is in; none outside a call.
fn suppressed(inner: &Inner) -> Option<bool> {
    let session = inner.session.as_ref()?;
    let voice = session.voice.as_ref()?;
    session.store.read(|state| {
        let channel = state.channels.get(&voice.channel_id)?;
        if channel.kind != ChannelType::GuildStageVoice {
            return Some(false);
        }
        // Until Discord says otherwise, a stage's newcomer listens.
        Some(state.voice_states.get(&(channel.guild_id, state.my_id()?)).is_none_or(|own| own.suppress))
    })
}

impl Shared {
    pub(super) fn stage_request(self: &Arc<Self>, request: Request) -> Value {
        let (http, server) = {
            let inner = self.call_side();
            let Some(session) = &inner.session else { return Value::Null };
            let (Request::StageSelf { channel, .. }
            | Request::StageSpeaker { channel, .. }
            | Request::StartStage { channel, .. }
            | Request::StageTopic { channel, .. }
            | Request::EndStage { channel }) = &request;
            let Some(server) = session.store.read(|state| state.channels.get(channel)?.guild_id) else { return Value::Null };
            (session.http.clone(), server)
        };
        let shared = self.clone();
        self.runtime.spawn(async move {
            let (result, what) = match request {
                Request::StageSelf { channel, listen, hand } => (http.set_stage_self(server, channel, listen, hand).await, "change your place on the stage"),
                Request::StageSpeaker { channel, user, listen } => (
                    http.set_stage_speaker(server, user, channel, listen).await,
                    if listen { "move them to the audience" } else { "invite them to speak" },
                ),
                Request::StartStage { channel, topic, notify } => (http.start_stage(channel, &topic, notify).await, "start the stage"),
                Request::StageTopic { channel, topic } => (http.edit_stage(channel, &topic).await, "change the stage"),
                Request::EndStage { channel } => (http.end_stage(channel).await, "end the stage"),
            };
            if let Err(error) = result {
                shared.trouble(&format!("Could not {what}: {error}"));
            }
        });
        Value::Null
    }

    /// Keeps the microphone off while the account is in a stage's audience.
    /// `anew`: the connection may have started over, and is told again.
    pub(super) fn sync_suppressed(&self, anew: bool) {
        let mut inner = self.call_side();
        let (Some(account), Some(suppressed)) = (inner.account, suppressed(&inner)) else { return };
        // One that starts over begins with nobody suppressed.
        if inner.calls.suppressed != suppressed || (anew && suppressed) {
            inner.calls.suppressed = suppressed;
            self.command(Command::SetSuppressed { account, suppressed });
        }
    }
}
