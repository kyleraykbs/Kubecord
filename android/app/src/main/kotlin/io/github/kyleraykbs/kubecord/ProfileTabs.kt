package io.github.kyleraykbs.kubecord

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay

private const val PROFILE = "Profile"
private const val BOARD = "Board"
private const val ACTIVITY = "Activity"

/** What they say of themselves ([info]) first, then what they have in common
 * with the account; the Board and what they do come last, as most people look
 * for neither. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ProfileTabs(people: PeopleModel, profile: Profile, info: @Composable () -> Unit) {
    val tabs = buildList {
        add(PROFILE)
        if (!profile.me) {
            add("Mutual Friends")
            add("Mutual Servers")
            if (profile.groups.isNotEmpty()) add("Mutual Groups")
        }
        // Only for who has something on it.
        if (profile.board.isNotEmpty()) add(BOARD)
        add(ACTIVITY)
    }
    var chosen by remember(profile.id) { mutableStateOf<String?>(null) }
    val tab = chosen?.takeIf { it in tabs } ?: tabs.first()
    PrimaryScrollableTabRow(tabs.indexOf(tab), Modifier.padding(top = 12.dp), containerColor = Color.Transparent, edgePadding = 8.dp) {
        for (name in tabs) Tab(
            tab == name, { chosen = name }, text = { Text(name) },
            // Their own colours may leave the accent hard to read here.
            selectedContentColor = MaterialTheme.colorScheme.onSurface, unselectedContentColor = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
    Column(Modifier.fillMaxWidth().padding(bottom = 8.dp)) {
        when (tab) {
            PROFILE -> info()
            BOARD -> for (part in profile.board) BoardView(part)
            ACTIVITY -> Activity(profile)
            "Mutual Friends" -> InCommon(profile.friends, profile.loading, "No mutual friends") { people.openProfile(it, null) }
            "Mutual Servers" -> InCommon(profile.servers, profile.loading, "No mutual servers") { people.goToServer(it) }
            else -> InCommon(profile.groups, false, "No mutual groups") { people.go(it) }
        }
    }
}

@Composable
private fun InCommon(list: List<Common>?, loading: Boolean, none: String, open: (String) -> Unit) {
    if (list == null) return if (loading) Spinner() else Empty("Not loaded")
    if (list.isEmpty()) return Empty(none)
    Column(Modifier.padding(start = 12.dp, end = 12.dp, top = 8.dp)) {
        for (each in list) PersonRow(each.name, each.icon, status = each.status, detail = each.detail, click = { open(each.id) })
    }
}

@Composable
private fun Empty(text: String) = Dim(text, Modifier.fillMaxWidth().padding(24.dp))

@Composable
private fun Activity(profile: Profile) {
    if (profile.doing.isNotEmpty()) Cards("Current activity", profile.doing)
    val recent = profile.recent
    when {
        recent == null -> when {
            profile.recentFailed -> Empty("Could not load the recent activity")
            profile.ask != null || profile.error != null -> Empty("Not loaded")
            else -> Spinner()
        }
        recent.isNotEmpty() -> Cards("Recent activity", recent)
        profile.doing.isEmpty() -> Empty("No recent activity")
    }
}

@Composable
private fun Cards(title: String, cards: List<Doing>) {
    Heading(title, Modifier.padding(start = 4.dp))
    Column(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(6.dp)) { for (card in cards) DoingCard(card) }
}

private fun signOf(sign: String) = when (sign) {
    "app" -> R.drawable.app
    "music" -> R.drawable.music
    "screen" -> R.drawable.screen_share
    "newRelease" -> R.drawable.star
    "newPlayer" -> R.drawable.person
    "streak" -> R.drawable.streak
    "trending" -> R.drawable.trending
    "returned" -> R.drawable.returned
    "marathon" -> R.drawable.clock
    "trophy" -> R.drawable.trophy
    "episode" -> R.drawable.list
    else -> R.drawable.game
}

@Composable
private fun Modifier.card() = fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh).padding(12.dp)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DoingCard(card: Doing) = Row(Modifier.card(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    Box(Modifier.size(52.dp).clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest), Alignment.Center) {
        // What it is, until (or unless) there is a picture.
        val sign = card.badges.firstOrNull()?.sign.orEmpty()
        Icon(painterResource(signOf(if (sign == "trophy") "game" else sign)), null, Modifier.size(26.dp), dim)
        if (card.picture != null) RemotePicture(card.picture, null, Modifier.fillMaxSize(), still = true)
    }
    Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
        Text(card.title, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        card.subtitle?.let { Dim(it, lines = 2) }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            for (badge in card.badges) Row(Modifier, Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
                Icon(painterResource(signOf(badge.sign)), null, Modifier.size(14.dp), dim)
                Text(badge.text, style = MaterialTheme.typography.labelMedium, color = dim)
                if (card.since != null) Clock(card.since)
            }
        }
    }
}

/** `1:02:03`, as `kc_state::recent::running`. */
fun running(since: Long, now: Long): String {
    val seconds = (now - since).coerceAtLeast(0) / 1000
    val (hours, minutes) = seconds / 3600 to seconds / 60 % 60
    return if (hours > 0) "%d:%02d:%02d".format(hours, minutes, seconds % 60) else "%d:%02d".format(minutes, seconds % 60)
}

/** How long it goes on for, counting while the app is on screen. */
@Composable
private fun Clock(since: Long) {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    val life = LocalLifecycleOwner.current
    LaunchedEffect(life) {
        life.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                now = System.currentTimeMillis()
                delay(1000)
            }
        }
    }
    Text(running(since, now), style = MaterialTheme.typography.labelMedium.copy(fontFeatureSettings = "tnum"), color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun BoardView(part: BoardPart) {
    var open by remember { mutableStateOf<BoardGame?>(null) }
    open?.let { GameAbout(it) { open = null } }
    Heading(part.title, Modifier.padding(start = 4.dp))
    if (!part.lines) return FlowRow(
        Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp),
    ) { for (game in part.games) Cover(game, 92.dp, Modifier.pressable { open = game }) }
    Column(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(6.dp)) {
        for (game in part.games) Row(Modifier.pressable(sink = 0.98f) { open = game }.card(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Cover(game, 66.dp)
            Column(Modifier.weight(1f), Arrangement.spacedBy(6.dp)) {
                Text(game.name, fontWeight = FontWeight.Medium)
                game.comment?.let { Text(it, style = MaterialTheme.typography.bodyMedium) }
                if (game.tags.isNotEmpty()) FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    for (tag in game.tags) Text(
                        tag, Modifier.clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest).padding(8.dp, 3.dp),
                        style = MaterialTheme.typography.labelMedium,
                    )
                }
            }
        }
    }
}

/** A game's cover; its name where there is none. */
@Composable
private fun Cover(game: BoardGame, width: Dp, modifier: Modifier = Modifier) = Box(
    modifier.width(width).aspectRatio(3f / 4).clip(RoundedCornerShape(10.dp)).background(MaterialTheme.colorScheme.surfaceContainerHighest)
        .clearAndSetSemantics { contentDescription = game.name },
    Alignment.Center,
) {
    val name = @Composable { lines: Int ->
        Text(
            game.name, Modifier.padding(6.dp), style = MaterialTheme.typography.labelMedium, textAlign = TextAlign.Center,
            maxLines = lines, overflow = TextOverflow.Ellipsis, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
    // Only an icon: whole, with the name below it. A cover goes over the name.
    if (game.cover != null && game.small) Column(horizontalAlignment = Alignment.CenterHorizontally) {
        RemotePicture(game.cover, null, Modifier.size(minOf(56.dp, width / 2)), ContentScale.Crop, still = true)
        name(2)
    } else {
        name(4)
        if (game.cover != null) RemotePicture(game.cover, null, Modifier.fillMaxSize(), ContentScale.Crop, still = true)
    }
}

/** What is known of a game. */
@Composable
private fun GameAbout(game: BoardGame, close: () -> Unit) = AlertDialog(
    close,
    title = { Text(game.name) },
    text = {
        Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
            game.made?.let { Dim(it) }
            game.about?.let { Text(it) }
            game.themes?.let { Dim(it) }
            if (game.made == null && game.about == null && game.themes == null) Text("Discord has nothing more to say about it.")
        }
    },
    confirmButton = { TextButton(close) { Text("Close") } },
)
