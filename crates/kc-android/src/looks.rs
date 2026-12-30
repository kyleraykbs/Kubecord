//! What Nitro, their server and their roles give people beside a face and a
//! name. Kotlin has the switches: all is told, and it draws what is wanted.

use kc_app::nitro_colors::{ProfileColors, number, readable};
use kc_core::Snowflake;
use kc_http::cdn;
use kc_state::{NameStyle, ServerTag, State, User};
use serde::Serialize;

/// The colours of a name, such as can be read on a dark and on a light page.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Colors {
    pub dark: Vec<u32>,
    pub light: Vec<u32>,
    /// They start over about every so many letters; else they are spread
    /// over the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<u32>,
}

impl Colors {
    fn of(stops: &[u32], every: Option<u32>, least: f32) -> Self {
        let on = |dark| stops.iter().map(|color| readable(*color, dark, least)).collect();
        Self { dark: on(true), light: on(false), every }
    }
}

/// A server's tag, which stands after a name.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub server: String,
    pub text: String,
    pub badge: Option<String>,
}

impl Tag {
    pub fn of(tag: ServerTag) -> Self {
        Self { server: tag.guild.to_string(), text: tag.tag, badge: tag.badge.map(|hash| cdn::tag_badge(tag.guild, &hash)) }
    }
}

/// The icon of a role: a picture or an emoji.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleIcon {
    pub name: String,
    pub picture: Option<String>,
    pub emoji: Option<String>,
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Looks {
    /// Discord's number of the font.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colors: Option<Colors>,
    /// What is around the avatar, at rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub around: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<Tag>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<RoleIcon>,
}

pub fn around(decoration: kc_state::Decoration) -> String {
    cdn::shop_picture(decoration.sku_id, None, false)
}

/// None for the many who have nothing of it.
pub fn looks(state: &State, guild: Option<Snowflake>, user: &User) -> Option<Looks> {
    // As it is now, not when they wrote.
    let user = state.users.get(&user.id).unwrap_or(user);
    let looks = Looks {
        font: state.name_font(guild, user).filter(|id| kc_app::web_fonts::NAME_FONTS.iter().any(|font| font.id == *id)),
        colors: state.name_colors(guild, user).filter(|colors| !colors.stops.is_empty()).map(|colors| Colors::of(&colors.stops, colors.every, 2.5)),
        around: state.decoration(guild, user).map(around),
        tag: user.server_tag().map(Tag::of),
        role: guild.and_then(|guild| state.icon_role(guild, user.id)).map(|role| {
            let picture = role.icon.as_deref().filter(|hash| !hash.is_empty()).map(|hash| cdn::role_icon(role.id, hash));
            RoleIcon { name: role.name.clone(), emoji: role.unicode_emoji.clone().filter(|_| picture.is_none()), picture }
        }),
    };
    (looks != Looks::default()).then_some(looks)
}

/// A name with its effect, for the profile, where it moves.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fancy {
    pub font: Option<u32>,
    pub effect: u32,
    pub colors: Colors,
}

pub fn fancy(style: &NameStyle) -> Option<Fancy> {
    let least = if matches!(style.effect_id, NameStyle::GRADIENT | NameStyle::GLOW | NameStyle::PRISM) { 2.5 } else { 3.0 };
    (!style.colors.is_empty() || style.font_id != 0).then(|| Fancy {
        font: Some(style.font_id),
        effect: style.effect_id,
        colors: Colors::of(&style.colors, None, least),
    })
}

/// The colours a profile lies on.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Theme {
    /// Dark text on light, else the other way round.
    pub light: bool,
    /// At the banner, and at the end.
    pub card: [u32; 2],
    pub button: u32,
}

pub fn theme([primary, secondary]: [u32; 2]) -> Theme {
    let colors = ProfileColors::of(primary, secondary);
    Theme { light: colors.light, card: colors.card.map(number), button: number(colors.button) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_member_has_the_looks_of_their_server_and_roles() {
        let store = kc_state::Store::default();
        store.apply("GUILD_CREATE", &json!({"id": "5", "name": "Garden", "roles": [
            {"id": "7", "name": "Waver", "position": 4, "permissions": "0", "unicode_emoji": "👋",
             "colors": {"primary_color": 0x101040, "secondary_color": 0xff_8800, "tertiary_color": null}, "color": 0x101040},
        ], "members": [{"roles": ["7"], "user": {
            "id": "2", "username": "ann", "avatar_decoration_data": {"asset": "a_1", "sku_id": "70"},
            "display_name_styles": {"font_id": 3, "effect_id": 2, "colors": [0xff0000, 0x00ff00]},
            "primary_guild": {"identity_guild_id": "5", "identity_enabled": true, "tag": "GRDN", "badge": "b1"},
        }}, {"roles": [], "user": {"id": "3", "username": "sam"}}], "channels": []}));
        store.read(|state| {
            let ann = &state.users[&Snowflake::new(2)];
            let there = looks(state, Some(Snowflake::new(5)), ann).unwrap();
            assert_eq!((there.font, there.role.as_ref().and_then(|role| role.emoji.as_deref())), (Some(3), Some("👋")));
            assert_eq!(there.tag.as_ref().unwrap().text, "GRDN");
            assert!(there.around.as_ref().unwrap().ends_with("/70/static"));
            // The role's, and brighter than that on a dark page.
            let colors = there.colors.unwrap();
            assert_eq!((colors.dark.len(), colors.every), (3, Some(13)));
            assert!(colors.dark[0] != 0x10_1040 && colors.light[0] == 0x10_1040);
            // Their own elsewhere, and no role.
            let own = looks(state, None, ann).unwrap();
            assert_eq!((own.colors.unwrap().every, own.role), (None, None));
            assert_eq!(looks(state, Some(Snowflake::new(5)), &state.users[&Snowflake::new(3)]), None);
        });
    }
}
