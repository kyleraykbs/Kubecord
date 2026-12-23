//! "Wave to say hi!": the sticker a join message offers.

use kc_core::Snowflake;
use kc_state::{Message, State};

/// The format of Discord's own animated stickers.
pub const LOTTIE: u8 = 3;

/// Discord's waving Wumpus, the sticker its "Wave to say hi" sends.
pub const WAVE_STICKER: Snowflake = Snowflake(749_054_660_769_218_631);

/// The stickers a join message's "Wave to say hi!" picks from (id and
/// format), in the web client's order (bundle of 2026-11).
const GREET_STICKERS: [(Snowflake, u8); 6] = [
    (WAVE_STICKER, LOTTIE),
    (Snowflake(751_606_379_340_365_864), LOTTIE),
    (Snowflake(754_108_890_559_283_200), LOTTIE),
    (Snowflake(781_291_131_828_699_156), 2),
    (Snowflake(816_087_792_291_282_944), LOTTIE),
    (Snowflake(819_128_604_311_027_752), LOTTIE),
];

/// The sticker a join message offers this account, as the web client picks
/// it: by the creation times of the account and the message, so it stays
/// the same each time the message is drawn.
pub fn greet_sticker(me: Option<Snowflake>, message: Snowflake) -> (Snowflake, u8) {
    let sum = me.map_or(0, Snowflake::timestamp) + message.timestamp();
    GREET_STICKERS[(sum % GREET_STICKERS.len() as u64) as usize]
}

/// Whether `message` offers a wave: someone else joined, where the web
/// client shows one - in a server that prompts for it, for people (not
/// bots), when this account may write here. Discord turns a wave down
/// ("Unknown message") where the server has switched the prompt off.
pub fn offers_wave(state: &State, guild: Option<Snowflake>, message: &Message) -> bool {
    message.kind == 7
        && state.my_id() != Some(message.author.id)
        && message.author.bot != Some(true)
        && guild.and_then(|id| state.guild(id)).is_some_and(|guild| guild.join_replies_allowed())
        && state.can_send(message.channel_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The web client's pick: (account time + message time) mod 6.
    #[test]
    fn a_join_message_offers_the_web_clients_sticker() {
        let at = |unix_ms: u64| Snowflake::from_unix_millis(unix_ms, 0);
        let me = at(1_600_000_000_000);
        assert_eq!(greet_sticker(Some(me), at(1_700_000_000_000)).0, GREET_STICKERS[(3_300_000_000_000u64 % 6) as usize].0);
        assert_eq!(greet_sticker(Some(me), at(1_700_000_000_001)).0, GREET_STICKERS[(3_300_000_000_001u64 % 6) as usize].0);
        assert_eq!(greet_sticker(None, at(1_700_000_000_000)).0, GREET_STICKERS[(1_700_000_000_000u64 % 6) as usize].0);
    }
}
