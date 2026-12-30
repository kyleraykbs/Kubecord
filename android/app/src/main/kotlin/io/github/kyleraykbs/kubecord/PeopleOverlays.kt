package io.github.kyleraykbs.kubecord

import androidx.compose.runtime.Composable
import androidx.compose.runtime.key

/** The screens and sheets of [PeopleModel] that are open, over the rest. */
@Composable
fun PeopleOverlays(model: AppModel) {
    val people = model.people
    for (page in people.pages) key(page) {
        when (page) {
            Page.FriendList -> FriendsPage(model)
            Page.Requests -> RequestsPage(model)
            Page.Inbox -> InboxPage(model)
            Page.Removals -> RemovalsPage(model)
            is Page.MemberList -> MembersPage(model, page)
            is Page.Threads -> ThreadsPage(model, page)
            is Page.Pick -> PickPage(model, page)
            is Page.EditProfile -> EditProfilePage(model, page)
            is Page.Admin -> AdminScreen(model, page.place)
        }
    }
    when (val sheet = people.sheet) {
        null -> {}
        is Sheet.OfDm -> DmMenu(model, sheet.dm)
        Sheet.Person -> ProfileSheet(model, people::closeSheet)
        else -> key(sheet) {
            BottomSheet(people::closeSheet) {
                when (sheet) {
                    Sheet.You -> YouView(model)
                    Sheet.AddServer -> AddServerView(people)
                    is Sheet.OfServer -> ServerMenuView(model)
                    is Sheet.ServerNotifications -> ServerNotificationsView(people)
                    is Sheet.OfPrivacy -> ServerPrivacyView(model, sheet.id)
                    is Sheet.OfChannel -> ChannelMenuView(model)
                    is Sheet.Invite -> InviteView(people, sheet)
                    is Sheet.Admin -> AdminSheet(model, sheet.place)
                    is Sheet.AddApp -> AddAppView(people, sheet.app)
                    is Sheet.NewThread -> NewThreadView(model, sheet)
                    is Sheet.OfDm, Sheet.Person -> {}
                }
            }
        }
    }
    people.mfa?.let { key(it) { MfaSheet(people, it) } }
    people.asked?.let {
        Confirm(it.title, it.text, "Do It Anyway", danger = false, close = { people.asked = null }, act = it.again)
    }
}
