//! Discord's sound packs and seasons: which of its sound files plays for a
//! sound, given the chosen pack and the day. Names are those of the web app
//! (`message1`, `winter_mute`); finding and playing the files is up to each
//! app. Packs and what they replace are the web app's own table (2026-12).

use serde::{Deserialize, Serialize};

/// A month and a day of it, both from 1, in local time.
pub type MonthDay = (u32, u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundPack {
    /// Discord's normal sounds; has every sound.
    #[default]
    Classic,
    Retro,
    Bubble,
    Ducky,
    Lofi,
    Asmr,
    Discodo,
    Halloween,
    Winter,
}

impl SoundPack {
    pub const ALL: [Self; 9] = [
        Self::Classic,
        Self::Retro,
        Self::Bubble,
        Self::Ducky,
        Self::Lofi,
        Self::Asmr,
        Self::Discodo,
        Self::Halloween,
        Self::Winter,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Classic => "Discord Default",
            Self::Retro => "Retro",
            Self::Bubble => "Bubble",
            Self::Ducky => "Ducky",
            Self::Lofi => "Lofi",
            Self::Asmr => "ASMR",
            Self::Discodo => "Discodo",
            Self::Halloween => "Halloween",
            Self::Winter => "Winter",
        }
    }

    /// Which sounds it has, for the settings.
    pub fn contents(self) -> &'static str {
        match self {
            Self::Classic => "Every sound",
            Self::Halloween => "Messages, calls, joining and leaving, mute and deafen",
            Self::Winter => "Calls, joining and leaving, mute and deafen",
            _ => "Messages",
        }
    }

    /// This pack's file for the default sound `name`, if it has one.
    pub fn sound(self, name: &'static str) -> Option<&'static str> {
        let message = |file| (name == "message1").then_some(file);
        match self {
            Self::Classic => Some(name),
            Self::Retro => message("bit_message1"),
            Self::Bubble => message("bop_message1"),
            Self::Ducky => message("ducky_message1"),
            Self::Lofi => message("lofi_message1"),
            Self::Asmr => message("asmr_message1"),
            Self::Discodo => message("discodo"),
            Self::Halloween => Some(match name {
                "message1" => "halloween_message1",
                "call_calling" => "halloween_call_calling",
                "call_ringing" => "halloween_call_ringing",
                "deafen" => "halloween_deafen",
                "undeafen" => "halloween_undeafen",
                "mute" => "halloween_mute",
                "unmute" => "halloween_unmute",
                "disconnect" => "halloween_disconnect",
                "user_join" => "halloween_user_join",
                "user_leave" => "halloween_user_leave",
                _ => return None,
            }),
            Self::Winter => Some(match name {
                "call_calling" => "winter_call_calling",
                "call_ringing" => "winter_call_ringing",
                "deafen" => "winter_deafen",
                "undeafen" => "winter_undeafen",
                "mute" => "winter_mute",
                "unmute" => "winter_unmute",
                "disconnect" => "winter_disconnect",
                "user_join" => "winter_user_join",
                "user_leave" => "winter_user_leave",
                _ => return None,
            }),
        }
    }

    /// The file that shows what the pack is like: its message sound, or
    /// joining a call when it has none.
    pub fn sample(self) -> &'static str {
        self.sound("message1")
            .or_else(|| self.sound("user_join"))
            .unwrap_or("message1")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    Halloween,
    Winter,
}

impl Season {
    /// The season on that day. Winter is the web app's own (14 December 2026
    /// to 4 January 2027, taken as every year's); it holds no dates for
    /// Halloween, so that is all of October.
    pub fn on(day: MonthDay) -> Option<Self> {
        match day {
            (10, _) => Some(Self::Halloween),
            (12, 14..) | (1, ..=4) => Some(Self::Winter),
            _ => None,
        }
    }

    pub fn pack(self) -> SoundPack {
        match self {
            Self::Halloween => SoundPack::Halloween,
            Self::Winter => SoundPack::Winter,
        }
    }
}

/// The files to try for the default sound `name`, best first: the season's
/// (when `seasonal`), the chosen pack's, the default. The last is always the
/// default, for when the others are not there.
pub fn choices(name: &'static str, pack: SoundPack, seasonal: bool, day: MonthDay) -> Vec<(SoundPack, &'static str)> {
    let season = Season::on(day).filter(|_| seasonal).map(Season::pack);
    let mut found: Vec<(SoundPack, &'static str)> = Vec::new();
    for pack in season.into_iter().chain([pack, SoundPack::Classic]) {
        if let Some(file) = pack.sound(name)
            && !found.iter().any(|(_, known)| *known == file)
        {
            found.push((pack, file));
        }
    }
    found
}

/// Every file to have at hand for the sounds `names` on any of `days`
/// (today, and a day ahead so a season's files are there when it starts).
pub fn needed(
    names: impl IntoIterator<Item = &'static str>,
    pack: SoundPack,
    seasonal: bool,
    days: &[MonthDay],
) -> Vec<&'static str> {
    let mut files: Vec<&str> = names
        .into_iter()
        .flat_map(|name| days.iter().flat_map(move |day| choices(name, pack, seasonal, *day)))
        .map(|(_, file)| file)
        .collect();
    files.sort_unstable();
    files.dedup();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(name: &'static str, pack: SoundPack, seasonal: bool, day: MonthDay) -> Vec<&'static str> {
        choices(name, pack, seasonal, day).into_iter().map(|(_, file)| file).collect()
    }

    #[test]
    fn seasons_start_and_end_on_their_days() {
        for (day, season) in [
            ((9, 30), None),
            ((10, 1), Some(Season::Halloween)),
            ((10, 31), Some(Season::Halloween)),
            ((11, 1), None),
            ((12, 13), None),
            ((12, 14), Some(Season::Winter)),
            ((12, 31), Some(Season::Winter)),
            ((1, 1), Some(Season::Winter)),
            ((1, 4), Some(Season::Winter)),
            ((1, 5), None),
            ((2, 29), None),
        ] {
            assert_eq!(Season::on(day), season, "{day:?}");
        }
    }

    #[test]
    fn the_season_comes_before_the_pack_and_the_default_is_last() {
        use SoundPack::*;
        assert_eq!(
            files("message1", Retro, true, (10, 31)),
            ["halloween_message1", "bit_message1", "message1"]
        );
        // Winter has no message sound: the chosen pack's plays.
        assert_eq!(files("message1", Retro, true, (1, 1)), ["bit_message1", "message1"]);
        assert_eq!(files("mute", Retro, true, (12, 31)), ["winter_mute", "mute"]);
        // Out of season, or switched off.
        assert_eq!(files("mute", Retro, true, (6, 1)), ["mute"]);
        assert_eq!(files("mute", Classic, false, (12, 31)), ["mute"]);
        // A seasonal pack can be chosen all year.
        assert_eq!(files("mute", Halloween, true, (6, 1)), ["halloween_mute", "mute"]);
        assert_eq!(
            files("mute", Halloween, true, (12, 25)),
            ["winter_mute", "halloween_mute", "mute"]
        );
        assert_eq!(files("mute", Winter, true, (12, 25)), ["winter_mute", "mute"]);
        // No pack has stream sounds.
        assert_eq!(files("stream_started", Winter, true, (12, 25)), ["stream_started"]);
    }

    #[test]
    fn needed_files_cover_a_season_about_to_start() {
        let names = ["mute", "message1", "mute"];
        assert_eq!(
            needed(names, SoundPack::Lofi, true, &[(12, 8), (12, 15)]),
            ["lofi_message1", "message1", "mute", "winter_mute"]
        );
        assert_eq!(
            needed(names, SoundPack::Classic, false, &[(12, 15)]),
            ["message1", "mute"]
        );
    }

    #[test]
    fn packs_have_a_sample_of_their_own_and_keep_their_saved_name() {
        let mut samples: Vec<&str> = SoundPack::ALL.iter().map(|pack| pack.sample()).collect();
        samples.sort_unstable();
        samples.dedup();
        assert_eq!(samples.len(), SoundPack::ALL.len());
        for pack in SoundPack::ALL {
            let saved = serde_json::to_string(&pack).unwrap();
            assert_eq!(serde_json::from_str::<SoundPack>(&saved).unwrap(), pack);
        }
        assert_eq!(serde_json::to_string(&SoundPack::Winter).unwrap(), r#""winter""#);
    }
}
