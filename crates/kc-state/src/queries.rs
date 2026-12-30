//! Read-only views over the state, shaped for the interface.

use std::collections::{HashMap, HashSet};

use kc_core::Snowflake;

use crate::channel::{Channel, ChannelType};
use crate::guild::{Emoji, Guild, Member, Presence, Relationship, Role, VoiceState};
use crate::message::Message;
use crate::permissions;
use crate::settings::{ChannelOverride, GuildEntry, GuildSettings};
use crate::state::State;
use crate::user::User;

/// What is going on in a server's voice channels, for the badge on its rail
/// icon. Ordered least to most: the badge shows the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VoiceActivity {
    /// Someone is in a voice channel.
    Voice,
    /// Someone has their camera on.
    Video,
    /// Someone is streaming (Go Live).
    Screen,
    /// A stage is live.
    Stage,
}

/// A category and the channels under it, in sidebar order. The first section
/// of a guild has no category and holds the channels outside any category.
#[derive(Clone, Debug)]
pub struct ChannelSection {
    pub category: Option<Channel>,
    /// Channels in order; a joined thread follows its parent channel.
    pub channels: Vec<Channel>,
}

/// Whether a channel is kept out of the list (see [`State::left_out`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeftOut {
    No,
    /// Until it is open or mentions the account.
    UntilWanted,
    /// Until it is open.
    Always,
}

impl State {
    pub fn my_id(&self) -> Option<Snowflake> {
        self.me.as_ref().map(|me| me.id)
    }

    pub fn guild(&self, id: Snowflake) -> Option<&Guild> {
        self.guilds.get(&id)
    }

    /// Guilds in sidebar order, folders flattened.
    pub fn ordered_guilds(&self) -> Vec<&Guild> {
        self.guild_entries()
            .into_iter()
            .flat_map(|entry| match entry {
                GuildEntry::Guild(id) => vec![id],
                GuildEntry::Folder { guild_ids, .. } => guild_ids,
            })
            .filter_map(|id| self.guilds.get(&id))
            .collect()
    }

    /// The server rail: folders and loose guilds in the user's order.
    ///
    /// `guild_folders` can name guilds the account has left and can miss
    /// guilds joined since the list was last saved. Unlisted guilds go first,
    /// most recently joined at the top, which is where the official client
    /// puts a newly joined guild.
    pub fn guild_entries(&self) -> Vec<GuildEntry> {
        let mut listed: HashSet<Snowflake> = HashSet::new();
        let mut entries = Vec::new();
        for folder in &self.guild_folders {
            let guild_ids: Vec<Snowflake> = folder
                .guild_ids
                .iter()
                .copied()
                .filter(|id| self.guilds.contains_key(id) && listed.insert(*id))
                .collect();
            if guild_ids.is_empty() {
                continue;
            }
            if folder.is_folder() {
                entries.push(GuildEntry::Folder {
                    id: folder.id.unwrap_or(0),
                    name: folder.name.clone().filter(|name| !name.is_empty()),
                    color: folder.color,
                    guild_ids,
                });
            } else {
                entries.extend(guild_ids.into_iter().map(GuildEntry::Guild));
            }
        }

        let mut unlisted: Vec<&Guild> = self
            .guild_order
            .iter()
            .filter(|id| !listed.contains(id))
            .filter_map(|id| self.guilds.get(id))
            .collect();
        unlisted.sort_by(|a, b| b.joined_at.cmp(&a.joined_at).then(b.id.cmp(&a.id)));
        let mut all: Vec<GuildEntry> = unlisted
            .into_iter()
            .map(|guild| GuildEntry::Guild(guild.id))
            .collect();
        all.extend(entries);
        all
    }

    /// Every channel of a guild sorted by position, without permission
    /// filtering or grouping.
    pub fn guild_channels(&self, guild_id: Snowflake) -> Vec<&Channel> {
        let mut channels: Vec<&Channel> = self
            .channels
            .values()
            .filter(|channel| channel.guild_id == Some(guild_id))
            .collect();
        channels.sort_by_key(|channel| channel.sort_key());
        channels
    }

    /// The channel sidebar of a guild: channels the account can see, grouped
    /// under their categories. Within a group text channels precede voice
    /// channels (the two have independent position counters), empty
    /// categories are dropped, and joined threads follow their parent.
    pub fn channel_tree(&self, guild_id: Snowflake) -> Vec<ChannelSection> {
        self.channel_tree_with_hidden(guild_id, false)
    }

    /// [`State::channel_tree`] without what the account left out of its list
    /// (see [`State::left_out`]); but `open`, the channels it has open, stay.
    pub fn channel_list(&self, guild_id: Snowflake, open: &[Snowflake]) -> Vec<ChannelSection> {
        let mut sections = self.channel_tree(guild_id);
        for section in &mut sections {
            // An open thread shows though it is not followed, or is closed.
            for thread in open.iter().filter_map(|id| self.channels.get(id)).filter(|channel| channel.kind.is_thread()) {
                let listed = section.channels.iter().any(|channel| channel.id == thread.id);
                let parent = section.channels.iter().position(|channel| Some(channel.id) == thread.parent_id);
                if let Some(parent) = parent.filter(|_| !listed) {
                    section.channels.insert(parent + 1, thread.clone());
                }
            }
            // What its threads have for it brings a channel back.
            let wanted: HashSet<Snowflake> = section
                .channels
                .iter()
                .filter(|thread| thread.kind.is_thread() && (open.contains(&thread.id) || self.unread(thread.id)))
                .filter_map(|thread| thread.parent_id)
                .collect();
            let gone: HashSet<Snowflake> = section
                .channels
                .iter()
                .filter(|channel| !open.contains(&channel.id))
                .filter(|channel| match self.left_out(channel) {
                    LeftOut::No => false,
                    LeftOut::UntilWanted => !wanted.contains(&channel.id) && self.mention_count(channel.id) == 0,
                    LeftOut::Always => !wanted.contains(&channel.id),
                })
                .map(|channel| channel.id)
                .collect();
            section.channels.retain(|channel| {
                !gone.contains(&channel.id)
                    && !(channel.kind.is_thread() && channel.parent_id.is_some_and(|parent| gone.contains(&parent)))
            });
        }
        sections.retain(|section| !section.channels.is_empty());
        sections
    }

    /// Whether a channel the account may view is kept out of its list, as the
    /// web client does: not picked in Browse Channels where the account picks
    /// (a community's voice channels are listed all the same), a page of the
    /// server's guide, or muted while muted ones are hidden.
    fn left_out(&self, channel: &Channel) -> LeftOut {
        let settings = channel.guild_id.and_then(|guild| self.guild_settings.get(&Some(guild)));
        let Some(settings) = settings.filter(|_| !channel.kind.is_thread()) else {
            return LeftOut::No;
        };
        if self.picks_channels(channel.guild_id) {
            let guide = channel.flags & Channel::RESOURCE != 0
                && channel.guild_id.and_then(|guild| self.guilds.get(&guild)).is_some_and(|guild| {
                    ["GUILD_ONBOARDING", "GUILD_SERVER_GUIDE"]
                        .iter()
                        .all(|feature| guild.features.iter().any(|has| has == feature))
                });
            if guide {
                return LeftOut::Always;
            }
            let picked = |id: Snowflake| {
                settings.channel_overrides.get(&id).is_some_and(|own| own.flags & ChannelOverride::CHOSEN != 0)
            };
            if !channel.kind.is_voice() && !picked(channel.id) && !channel.parent_id.is_some_and(picked) {
                return LeftOut::UntilWanted;
            }
        }
        if settings.hide_muted_channels && self.mute_active(channel.guild_id, channel.id, &crate::time::now_iso()) {
            return LeftOut::UntilWanted;
        }
        LeftOut::No
    }

    /// Whether the account picks which channels of this server it lists.
    fn picks_channels(&self, guild_id: Option<Snowflake>) -> bool {
        let settings = self.guild_settings.get(&guild_id);
        settings.is_some_and(|settings| settings.flags & GuildSettings::CHOOSES_CHANNELS != 0)
            && guild_id.and_then(|guild| self.guilds.get(&guild)).is_some_and(Guild::is_community)
    }

    /// [`State::channel_tree`], with `hidden` also listing the channels the
    /// account may not view (Settings → Features → Show Hidden Channels), in
    /// their category and position. Discord sends a user account every
    /// channel of its servers, whatever it may see; the web client only
    /// leaves them out of its list. Threads are never hidden ones: the
    /// account cannot have joined a thread of a channel it cannot see.
    pub fn channel_tree_with_hidden(&self, guild_id: Snowflake, hidden: bool) -> Vec<ChannelSection> {
        let all: Vec<&Channel> = self
            .channels
            .values()
            .filter(|channel| channel.guild_id == Some(guild_id))
            .collect();

        let mut threads: HashMap<Snowflake, Vec<&Channel>> = HashMap::new();
        for channel in &all {
            if channel.kind.is_thread()
                && channel.member.is_some()
                && !channel
                    .thread_metadata
                    .as_ref()
                    .is_some_and(|metadata| metadata.archived)
                && let Some(parent) = channel.parent_id
            {
                threads.entry(parent).or_default().push(channel);
            }
        }
        for list in threads.values_mut() {
            list.sort_by_key(|thread| std::cmp::Reverse(thread.id));
        }

        let voice_last = |channel: &Channel| {
            matches!(
                channel.kind,
                ChannelType::GuildVoice | ChannelType::GuildStageVoice
            )
        };
        let order = |channel: &&Channel| {
            (
                voice_last(channel),
                channel.position.unwrap_or(0),
                channel.id.get(),
            )
        };
        let visible = |channel: &Channel| {
            hidden || self.permissions_in(channel.id) & permissions::VIEW_CHANNEL != 0
        };

        let children_of = |parent: Option<Snowflake>| -> Vec<Channel> {
            let mut children: Vec<&Channel> = all
                .iter()
                .copied()
                .filter(|channel| {
                    channel.kind.is_listed()
                        && !channel.kind.is_category()
                        && !channel.kind.is_thread()
                        && channel.parent_id == parent
                        && visible(channel)
                })
                .collect();
            children.sort_by_key(order);
            let mut out = Vec::new();
            for channel in children {
                out.push(channel.clone());
                for thread in threads.get(&channel.id).into_iter().flatten() {
                    out.push((*thread).clone());
                }
            }
            out
        };

        let mut sections = Vec::new();
        let orphans = children_of(None);
        if !orphans.is_empty() {
            sections.push(ChannelSection {
                category: None,
                channels: orphans,
            });
        }
        let mut categories: Vec<&Channel> = all
            .iter()
            .copied()
            .filter(|channel| channel.kind.is_category())
            .collect();
        categories.sort_by_key(|category| (category.position.unwrap_or(0), category.id.get()));
        for category in categories {
            let channels = children_of(Some(category.id));
            if !channels.is_empty() {
                sections.push(ChannelSection {
                    category: Some(category.clone()),
                    channels,
                });
            }
        }
        sections
    }

    /// DM and group-DM channels, most recent conversation first.
    /// DMs, most recent first (pending message requests aside).
    pub fn dm_channels(&self) -> Vec<&Channel> {
        let mut channels: Vec<&Channel> = self
            .channels
            .values()
            .filter(|channel| channel.is_private() && !channel.is_request())
            .collect();
        channels.sort_by_key(|channel| {
            std::cmp::Reverse(self.last_message_id(channel.id).unwrap_or(channel.id))
        });
        channels
    }

    /// The live stage in a stage channel, if any.
    pub fn stage_instance(&self, channel_id: Snowflake) -> Option<&crate::guild::StageInstance> {
        let guild_id = self.channels.get(&channel_id)?.guild_id?;
        self.guilds
            .get(&guild_id)?
            .stage_instances
            .iter()
            .find(|stage| stage.channel_id == channel_id)
    }

    /// Pending message requests (or, with `spam`, the ones Discord took for
    /// spam), newest first.
    pub fn message_requests(&self, spam: bool) -> Vec<&Channel> {
        let mut channels: Vec<&Channel> = self
            .channels
            .values()
            .filter(|channel| channel.is_request() && channel.is_spam.unwrap_or(false) == spam)
            .collect();
        channels.sort_by_key(|channel| {
            std::cmp::Reverse(self.last_message_id(channel.id).unwrap_or(channel.id))
        });
        channels
    }

    /// The existing one-to-one DM with a user, if any.
    pub fn dm_with(&self, user_id: Snowflake) -> Option<&Channel> {
        self.channels.values().find(|channel| {
            channel
                .dm_recipient()
                .is_some_and(|recipient| recipient.id == user_id)
        })
    }

    pub fn messages(&self, channel_id: Snowflake) -> Vec<Message> {
        self.messages
            .get(&channel_id)
            .map(|buffer| buffer.messages().to_vec())
            .unwrap_or_default()
    }

    pub fn last_message_id(&self, channel_id: Snowflake) -> Option<Snowflake> {
        let newest_loaded = self
            .messages
            .get(&channel_id)
            .and_then(crate::state::MessageBuffer::newest_sent);
        let reported = self
            .channels
            .get(&channel_id)
            .and_then(|channel| channel.last_message_id);
        newest_loaded.max(reported)
    }

    // -- permissions -----------------------------------------------------

    pub fn member(&self, guild_id: Snowflake, user_id: Snowflake) -> Option<&Member> {
        self.members.get(&(guild_id, user_id))
    }

    /// The account's effective permissions in a channel. Private channels and
    /// channels of unknown guilds allow everything, so a missing cache entry
    /// never hides a channel.
    pub fn permissions_in(&self, channel_id: Snowflake) -> u64 {
        let Some(channel) = self.channels.get(&channel_id) else {
            return permissions::ALL;
        };
        let (Some(guild_id), Some(me)) = (channel.guild_id, self.my_id()) else {
            return permissions::ALL;
        };
        let Some(guild) = self.guilds.get(&guild_id) else {
            return permissions::ALL;
        };
        if guild.roles.is_empty() {
            return permissions::ALL;
        }
        // Threads inherit the overwrites of their parent channel.
        let source = if channel.kind.is_thread() {
            channel
                .parent_id
                .and_then(|parent| self.channels.get(&parent))
                .unwrap_or(channel)
        } else {
            channel
        };
        permissions::in_channel(guild, source, me, self.member(guild_id, me))
    }

    pub fn can(&self, channel_id: Snowflake, permission: u64) -> bool {
        self.permissions_in(channel_id) & permission != 0
    }

    /// Whether the account may post in a channel.
    pub fn can_send(&self, channel_id: Snowflake) -> bool {
        let kind = self.channels.get(&channel_id).map(|channel| channel.kind);
        if kind.is_some_and(|kind| !kind.holds_messages()) {
            return false;
        }
        let is_thread = kind.is_some_and(ChannelType::is_thread);
        let needed = if is_thread {
            permissions::SEND_MESSAGES_IN_THREADS
        } else {
            permissions::SEND_MESSAGES
        };
        let granted = self.permissions_in(channel_id);
        let locked = self.channels.get(&channel_id).is_some_and(Channel::is_locked);
        granted & permissions::VIEW_CHANNEL != 0
            && granted & needed != 0
            && (!locked || granted & permissions::MANAGE_THREADS != 0)
    }

    /// The slowmode that applies to the account in a channel, in seconds:
    /// `None` when the channel has none, or when Manage Messages or Manage
    /// Channel exempts the account (as Discord does).
    pub fn slowmode(&self, channel_id: Snowflake) -> Option<u32> {
        let seconds = self
            .channels
            .get(&channel_id)?
            .rate_limit_per_user
            .filter(|seconds| *seconds > 0)?;
        let exempt = self.permissions_in(channel_id)
            & (permissions::MANAGE_MESSAGES | permissions::MANAGE_CHANNELS)
            != 0;
        (!exempt).then_some(seconds)
    }

    // -- names and colours -----------------------------------------------

    pub fn role(&self, guild_id: Snowflake, role_id: Snowflake) -> Option<&Role> {
        self.guilds
            .get(&guild_id)?
            .roles
            .iter()
            .find(|role| role.id == role_id)
    }

    /// The name to show for a user: guild nickname, then friend nickname,
    /// then the global display name.
    pub fn display_name(&self, guild_id: Option<Snowflake>, user: &User) -> String {
        if let Some(nick) = guild_id
            .and_then(|guild_id| self.member(guild_id, user.id))
            .and_then(|member| member.nick.as_deref())
            .filter(|nick| !nick.is_empty())
        {
            return nick.to_owned();
        }
        if guild_id.is_none()
            && let Some(nick) = self
                .relationships
                .get(&user.id)
                .and_then(|relationship| relationship.nickname.as_deref())
                .filter(|nick| !nick.is_empty())
        {
            return nick.to_owned();
        }
        user.display_name().to_owned()
    }

    /// The colour of the member's highest role that has one.
    pub fn member_color(&self, guild_id: Snowflake, user_id: Snowflake) -> Option<u32> {
        self.color_role(guild_id, user_id).map(|role| role.color)
    }

    fn color_role(&self, guild_id: Snowflake, user_id: Snowflake) -> Option<&crate::Role> {
        let member = self.member(guild_id, user_id)?;
        let guild = self.guilds.get(&guild_id)?;
        guild
            .roles
            .iter()
            .filter(|role| role.color != 0 && member.roles.contains(&role.id))
            .max_by_key(|role| (role.position, std::cmp::Reverse(role.id)))
    }

    /// The font `user` has for their name, there or everywhere.
    pub fn name_font(&self, guild_id: Option<Snowflake>, user: &User) -> Option<u32> {
        self.name_style(guild_id, user).map(|style| style.font_id)
    }

    /// How `user`'s name is drawn, there or everywhere.
    pub fn name_style<'a>(&'a self, guild_id: Option<Snowflake>, user: &'a User) -> Option<&'a crate::NameStyle> {
        let there = guild_id.and_then(|guild| self.member(guild, user.id)?.display_name_styles.as_ref());
        there.or(user.display_name_styles.as_ref())
    }

    /// The colours `user`'s name goes through in a list or the chat, when it
    /// has more than one: in a server their role's, elsewhere their own.
    pub fn name_colors(&self, guild_id: Option<Snowflake>, user: &User) -> Option<crate::NameColors> {
        /// A role's colours start over every 100 pixels.
        const LETTERS: u32 = 13;
        let Some(guild_id) = guild_id else {
            return self.name_style(None, user)?.letter_colors();
        };
        let colors = self.color_role(guild_id, user.id)?.colors.as_ref()?;
        let mut stops = vec![colors.primary_color, colors.secondary_color?];
        stops.extend(colors.tertiary_color);
        stops.push(colors.primary_color);
        Some(crate::NameColors { stops, every: Some(LETTERS) })
    }

    /// What `user` has around their avatar, there or everywhere.
    pub fn decoration(&self, guild_id: Option<Snowflake>, user: &User) -> Option<crate::Decoration> {
        let there = guild_id.and_then(|guild| self.member(guild, user.id)?.avatar_decoration_data);
        there.or(user.avatar_decoration_data)
    }

    /// The member's highest role that has a picture or an emoji.
    pub fn icon_role(&self, guild_id: Snowflake, user_id: Snowflake) -> Option<&crate::Role> {
        let member = self.member(guild_id, user_id)?;
        let given = |text: &Option<String>| text.as_deref().is_some_and(|text| !text.is_empty());
        self.guilds
            .get(&guild_id)?
            .roles
            .iter()
            .filter(|role| (given(&role.icon) || given(&role.unicode_emoji)) && member.roles.contains(&role.id))
            .max_by_key(|role| (role.position, std::cmp::Reverse(role.id)))
    }

    /// The title of a channel: its name, or the recipients of a DM.
    pub fn channel_title(&self, channel: &Channel) -> String {
        if let Some(name) = channel.name.as_deref().filter(|name| !name.is_empty()) {
            return name.to_owned();
        }
        match channel.recipients.as_deref() {
            Some([]) | None if channel.is_private() => "Unnamed".to_owned(),
            Some(recipients) => recipients
                .iter()
                .map(|user| self.display_name(None, user))
                .collect::<Vec<_>>()
                .join(", "),
            None => channel.id.to_string(),
        }
    }

    // -- unread ----------------------------------------------------------

    fn mute_active(&self, guild_id: Option<Snowflake>, channel_id: Snowflake, now: &str) -> bool {
        self.guild_settings
            .get(&guild_id)
            .and_then(|settings| settings.channel_overrides.get(&channel_id))
            .is_some_and(|channel| channel.mute.active(now))
    }

    /// Whether a channel is muted, directly or through its category (a
    /// thread: through its channel, or that one's category).
    pub fn is_muted(&self, channel_id: Snowflake) -> bool {
        let now = crate::time::now_iso();
        let mut here = self.channels.get(&channel_id);
        for _ in 0..3 {
            let Some(channel) = here else {
                break;
            };
            if self.mute_active(channel.guild_id, channel.id, &now) {
                return true;
            }
            here = channel.parent_id.and_then(|parent| self.channels.get(&parent));
        }
        false
    }

    pub fn guild_muted(&self, guild_id: Snowflake) -> bool {
        self.guild_settings
            .get(&Some(guild_id))
            .is_some_and(|settings| settings.mute.active(&crate::time::now_iso()))
    }

    /// When the first of the mutes in force that end by themselves does.
    pub fn next_mute_end(&self, now_ms: u64) -> Option<u64> {
        self.guild_settings
            .values()
            .flat_map(|settings| {
                std::iter::once(&settings.mute).chain(settings.channel_overrides.values().map(|own| &own.mute))
            })
            .filter(|mute| mute.muted)
            .filter_map(|mute| crate::time::iso_to_unix_millis(mute.end_time.as_deref()?))
            .filter(|end| *end > now_ms)
            .min()
    }

    /// The mute of a server, or of a channel (`None` before it: a DM), if it
    /// is in force.
    pub fn mute_of(&self, guild_id: Option<Snowflake>, channel_id: Option<Snowflake>) -> Option<crate::settings::Mute> {
        let settings = self.guild_settings.get(&guild_id)?;
        let mute = match channel_id {
            Some(channel) => &settings.channel_overrides.get(&channel)?.mute,
            None => &settings.mute,
        };
        mute.active(&crate::time::now_iso()).then(|| mute.clone())
    }

    pub fn mention_count(&self, channel_id: Snowflake) -> u32 {
        self.read_states
            .get(&channel_id)
            .map_or(0, |state| state.mention_count)
    }

    /// Whether a channel has messages the account has not read, ignoring
    /// mutes. Voice-only and container channels never count; a channel with
    /// no read state counts only for messages sent after the account joined.
    /// A forum is as new as its newest post.
    fn has_unread(&self, channel: &Channel) -> bool {
        if !channel.kind.is_text() {
            return false;
        }
        if channel.kind.is_thread() && channel.member.is_none() {
            return false;
        }
        let Some(last) = self.last_message_id(channel.id) else {
            return false;
        };
        match self
            .read_states
            .get(&channel.id)
            .and_then(|state| state.last_message_id)
        {
            Some(read) => last > read,
            None => {
                let joined = channel
                    .guild_id
                    .and_then(|guild_id| self.guilds.get(&guild_id))
                    .and_then(|guild| guild.joined_at.as_deref())
                    .and_then(crate::time::iso_to_snowflake);
                joined.is_none_or(|joined| last > joined)
            }
        }
    }

    /// Whether the account is friends with `user` (a request is not enough).
    pub fn is_friend(&self, user: Snowflake) -> bool {
        self.relationships
            .get(&user)
            .is_some_and(|relationship| relationship.kind == crate::Relationship::FRIEND)
    }

    /// Whether the sidebar should mark a channel unread: unread messages in a
    /// visible channel that is not muted, or any mention.
    pub fn unread(&self, channel_id: Snowflake) -> bool {
        let Some(channel) = self.channels.get(&channel_id) else {
            return false;
        };
        if !self.can(channel_id, permissions::VIEW_CHANNEL) {
            return false;
        }
        if self.mention_count(channel_id) > 0 {
            return true;
        }
        !self.is_muted(channel_id) && self.has_unread(channel) && self.left_out(channel) == LeftOut::No
    }

    /// Whether the inbox lists a channel as unread: as [`Self::unread`], but
    /// nothing of a muted server except mentions.
    pub fn unread_in_inbox(&self, channel_id: Snowflake) -> bool {
        let guild = self.channels.get(&channel_id).and_then(|channel| channel.guild_id);
        self.unread(channel_id)
            && (self.mention_count(channel_id) > 0 || !guild.is_some_and(|guild| self.guild_muted(guild)))
    }

    /// `(has unread, mention count)` for a guild's rail icon. A muted guild
    /// only reports mentions.
    pub fn guild_unread(&self, guild_id: Snowflake) -> (bool, u32) {
        let muted = self.guild_muted(guild_id);
        let (mut unread, mut mentions) = (false, 0);
        for channel in self.channels.values().filter(|channel| channel.guild_id == Some(guild_id)) {
            self.count_unread(channel, muted, &mut unread, &mut mentions);
        }
        (unread || mentions > 0, mentions)
    }

    /// [`Self::guild_unread`] of every server with anything unread, in one
    /// pass over the channels: asked one server at a time, the rail of an
    /// account in a hundred of them went over all channels a hundred times.
    pub fn guilds_unread(&self) -> HashMap<Snowflake, (bool, u32)> {
        // Muted, unread and mentions so far.
        let mut guilds: HashMap<Snowflake, (bool, bool, u32)> = HashMap::new();
        for channel in self.channels.values() {
            let Some(guild) = channel.guild_id else { continue };
            let (muted, unread, mentions) =
                guilds.entry(guild).or_insert_with(|| (self.guild_muted(guild), false, 0));
            self.count_unread(channel, *muted, unread, mentions);
        }
        guilds
            .into_iter()
            .filter(|(_, (_, unread, mentions))| *unread || *mentions > 0)
            .map(|(guild, (_, _, mentions))| (guild, (true, mentions)))
            .collect()
    }

    fn count_unread(&self, channel: &Channel, guild_muted: bool, unread: &mut bool, mentions: &mut u32) {
        let mentioned = self.mention_count(channel.id);
        let maybe_unread = !*unread && !guild_muted && self.has_unread(channel);
        // The cheap questions first: this runs each time the rail is drawn,
        // and few channels have anything new.
        if (mentioned == 0 && !maybe_unread) || !self.can(channel.id, permissions::VIEW_CHANNEL) {
            return;
        }
        *mentions += mentioned;
        *unread |= maybe_unread && !self.is_muted(channel.id) && self.left_out(channel) == LeftOut::No;
    }

    /// What the web client acknowledges when servers are marked read (a
    /// server's or folder's "Mark As Read"): per server, every channel the
    /// account can open (text-like, then voice) and its joined active
    /// threads, each at its newest message, keeping the ones that are
    /// unread or mentioned, plus every forum and media channel at `now` (a
    /// snowflake of the present: they have no messages of their own, and
    /// the web client always sends them). Unread mutes do not matter here.
    /// `(channel, message)` pairs in order, for `/read-states/ack-bulk`.
    pub fn guild_read_acks(&self, guild_ids: &[Snowflake], now: Snowflake) -> Vec<(Snowflake, Snowflake)> {
        let forum_like =
            |channel: &Channel| matches!(channel.kind, ChannelType::GuildForum | ChannelType::GuildMedia);
        let mut acks = Vec::new();
        for guild_id in guild_ids {
            let mut channels: Vec<&Channel> = self
                .channels
                .values()
                .filter(|channel| channel.guild_id == Some(*guild_id))
                .filter(|channel| !channel.kind.is_category() && !channel.kind.is_thread())
                .filter(|channel| self.can(channel.id, permissions::VIEW_CHANNEL))
                .collect();
            let vocal = |channel: &Channel| {
                matches!(channel.kind, ChannelType::GuildVoice | ChannelType::GuildStageVoice)
            };
            channels.sort_by_key(|channel| (vocal(channel), channel.position.unwrap_or(0), channel.id));
            let parents: HashSet<Snowflake> = channels
                .iter()
                .filter(|channel| !vocal(channel))
                .map(|channel| channel.id)
                .collect();
            let mut threads: Vec<&Channel> = self
                .channels
                .values()
                .filter(|channel| {
                    channel.kind.is_thread()
                        && channel.member.is_some()
                        && !channel.thread_metadata.as_ref().is_some_and(|meta| meta.archived)
                        && channel.parent_id.is_some_and(|parent| parents.contains(&parent))
                })
                .collect();
            threads.sort_by_key(|thread| thread.id);
            for channel in channels.into_iter().chain(threads) {
                if forum_like(channel) {
                    acks.push((channel.id, now));
                } else if let Some(newest) = self.last_message_id(channel.id)
                    && (self.has_unread(channel) || self.mention_count(channel.id) > 0)
                {
                    acks.push((channel.id, newest));
                }
            }
        }
        acks
    }

    /// The servers with anything to mark read (unread messages or mentions
    /// in a channel the account can open, muted or not), in rail order.
    pub fn unread_guilds(&self) -> Vec<Snowflake> {
        let unread: HashSet<Snowflake> = self
            .channels
            .values()
            .filter(|channel| channel.guild_id.is_some())
            .filter(|channel| self.has_unread(channel) || self.mention_count(channel.id) > 0)
            .filter(|channel| self.can(channel.id, permissions::VIEW_CHANNEL))
            .filter_map(|channel| channel.guild_id)
            .collect();
        self.guild_entries()
            .into_iter()
            .flat_map(|entry| match entry {
                GuildEntry::Guild(id) => vec![id],
                GuildEntry::Folder { guild_ids, .. } => guild_ids,
            })
            .filter(|id| unread.contains(id))
            .collect()
    }

    /// Unread private channels with their badge counts, newest first.
    pub fn unread_dms(&self) -> Vec<(&Channel, u32)> {
        self.dm_channels()
            .into_iter()
            .filter(|channel| self.unread(channel.id))
            .map(|channel| (channel, self.mention_count(channel.id).max(1)))
            .collect()
    }

    // -- people ----------------------------------------------------------

    pub fn presence(&self, user_id: Snowflake) -> Option<&Presence> {
        self.presences.get(&user_id)
    }

    /// `online`, `idle`, `dnd` or `offline`. The account's own status comes
    /// from its sessions; the gateway never sends it a presence for itself.
    /// The status their avatar's dot shows: [`State::status_of`], except
    /// `online-mobile` when they are online on a phone only (a phone is
    /// drawn instead of the dot).
    pub fn dot_status(&self, user_id: Snowflake) -> String {
        let status = self.status_of(user_id);
        let mobile = self.my_id() != Some(user_id)
            && status == "online"
            && self.presences.get(&user_id).is_some_and(Presence::on_mobile);
        if mobile { "online-mobile".to_owned() } else { status.to_owned() }
    }

    /// The kinds of client someone is on now (`desktop`, `mobile`, `web`).
    pub fn devices_of(&self, user_id: Snowflake) -> Vec<String> {
        self.presences
            .get(&user_id)
            .map(|presence| presence.devices().into_iter().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    pub fn status_of(&self, user_id: Snowflake) -> &str {
        if self.my_id() == Some(user_id) {
            return match self.status.as_deref() {
                Some("invisible") | None => "offline",
                Some(status) => status,
            };
        }
        self.presences
            .get(&user_id)
            .map_or("offline", Presence::status)
    }

    /// Relationships of one kind with their users, sorted by name.
    pub fn relationships_of(&self, kind: u8) -> Vec<(&Relationship, &User)> {
        let mut list: Vec<(&Relationship, &User)> = self
            .relationships
            .values()
            .filter(|relationship| relationship.kind == kind)
            .filter_map(|relationship| Some((relationship, self.users.get(&relationship.id)?)))
            .collect();
        list.sort_by_key(|(_, user)| self.display_name(None, user).to_lowercase());
        list
    }

    pub fn is_blocked(&self, user_id: Snowflake) -> bool {
        self.relationships
            .get(&user_id)
            .is_some_and(|relationship| relationship.kind == Relationship::BLOCKED)
    }

    pub fn users_in_channel_voice(&self, guild_id: Snowflake, channel_id: Snowflake) -> Vec<User> {
        self.voice_states
            .values()
            .filter(|state| {
                state.guild_id == Some(guild_id) && state.channel_id == Some(channel_id)
            })
            .filter_map(|state| self.users.get(&state.user_id).cloned())
            .collect()
    }

    /// Everyone in the call in a channel, a server's or a DM's.
    pub fn people_in_call(&self, channel_id: Snowflake) -> HashSet<Snowflake> {
        self.voice_states
            .values()
            .filter(|voice| voice.channel_id == Some(channel_id))
            .map(|voice| voice.user_id)
            .collect()
    }

    /// What a server's rail icon shows about its voice channels when the
    /// account is not in one of them, as the web client works it out: a
    /// live stage anyone may see, else the busiest thing someone is doing
    /// in a voice channel the account can see (streaming, then camera, then
    /// just talking). A muted server, muted channels, the AFK channel and
    /// blocked people are left out; stage channels count only by their
    /// stage being live.
    pub fn guild_voice_activity(&self, guild_id: Snowflake) -> Option<VoiceActivity> {
        if self.guild_muted(guild_id) {
            return None;
        }
        let guild = self.guilds.get(&guild_id)?;
        if guild
            .stage_instances
            .iter()
            .any(|stage| self.can(stage.channel_id, permissions::VIEW_CHANNEL))
        {
            return Some(VoiceActivity::Stage);
        }
        let mut busiest = None;
        for voice in self.voice_states.values() {
            if voice.guild_id != Some(guild_id) || self.is_blocked(voice.user_id) {
                continue;
            }
            let Some(channel_id) = voice.channel_id else {
                continue;
            };
            let counts = Some(channel_id) != guild.afk_channel_id
                && self
                    .channels
                    .get(&channel_id)
                    .is_some_and(|channel| channel.kind != ChannelType::GuildStageVoice)
                && self.can(channel_id, permissions::VIEW_CHANNEL)
                && !self.is_muted(channel_id);
            if !counts {
                continue;
            }
            let activity = if voice.self_stream {
                VoiceActivity::Screen
            } else if voice.self_video {
                VoiceActivity::Video
            } else {
                VoiceActivity::Voice
            };
            busiest = busiest.max(Some(activity));
            if activity == VoiceActivity::Screen {
                break;
            }
        }
        busiest
    }

    pub fn guild_voice_states(&self, guild_id: Snowflake) -> Vec<&VoiceState> {
        self.voice_states
            .values()
            .filter(|state| state.guild_id == Some(guild_id))
            .collect()
    }

    pub fn guild_member_users(&self, guild_id: Snowflake) -> Vec<User> {
        let mut users: Vec<User> = self
            .guild_members
            .get(&guild_id)
            .into_iter()
            .flatten()
            .filter_map(|user_id| self.users.get(user_id).cloned())
            .collect();
        users.sort_by_key(|user| user.display_name().to_lowercase());
        users
    }

    pub fn all_user_ids(&self) -> HashSet<Snowflake> {
        self.users.keys().copied().collect()
    }

    // -- emoji -----------------------------------------------------------

    /// Finds a custom emoji by id in any guild.
    pub fn emoji(&self, emoji_id: Snowflake) -> Option<(&Guild, &Emoji)> {
        self.guilds.values().find_map(|guild| {
            guild
                .emojis
                .iter()
                .find(|emoji| emoji.id == emoji_id)
                .map(|emoji| (guild, emoji))
        })
    }

    /// Custom emoji the account can send in a context, grouped by guild with
    /// the current guild first. Without Nitro only static, unrestricted emoji
    /// of the current guild are sendable; with it, every available emoji.
    pub fn sendable_emojis(
        &self,
        guild_id: Option<Snowflake>,
        nitro: bool,
    ) -> Vec<(&Guild, Vec<&Emoji>)> {
        let me = self.my_id();
        let mut groups: Vec<(&Guild, Vec<&Emoji>)> = self
            .ordered_guilds()
            .into_iter()
            .filter(|guild| nitro || Some(guild.id) == guild_id)
            .map(|guild| {
                let my_roles = me
                    .and_then(|me| self.member(guild.id, me))
                    .map(|member| member.roles.as_slice())
                    .unwrap_or(&[]);
                let emojis: Vec<&Emoji> = guild
                    .emojis
                    .iter()
                    .filter(|emoji| {
                        emoji.available
                            && (nitro || !emoji.animated)
                            && (emoji.roles.is_empty()
                                || emoji.roles.iter().any(|role| my_roles.contains(role)))
                    })
                    .collect();
                (guild, emojis)
            })
            .filter(|(_, emojis)| !emojis.is_empty())
            .collect();
        groups.sort_by_key(|(guild, _)| Some(guild.id) != guild_id);
        groups
    }
}
