package io.github.kyleraykbs.kubecord

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.edit
import androidx.core.content.getSystemService
import androidx.lifecycle.compose.LifecycleResumeEffect

/** What the phone has to allow for messages to arrive, asked one at a time. */
enum class Setup(val ask: String) {
    NOTIFICATIONS("Let Kubecord show notifications, so you see new messages even while you are at your computer."),
    BATTERY("Let Kubecord run in the background, or Android puts it to sleep and messages arrive late."),
    ;

    private fun done(context: Context) = when (this) {
        NOTIFICATIONS -> NotificationManagerCompat.from(context).areNotificationsEnabled()
        BATTERY -> context.getSystemService<PowerManager>()!!.isIgnoringBatteryOptimizations(context.packageName)
    }

    companion object {
        fun next(context: Context): Setup? =
            entries.firstOrNull { !it.done(context) && !choices(context).getBoolean(it.name, false) }

        fun notNow(context: Context, setup: Setup) = choices(context).edit { putBoolean(setup.name, true) }

        private fun choices(context: Context) = context.getSharedPreferences("not-now", Context.MODE_PRIVATE)
    }
}

/** Asks for the next thing missing, above the conversations. */
@Composable
fun SetupCard() {
    val context = LocalContext.current
    val activity = LocalActivity.current
    var next by remember { mutableStateOf(Setup.next(context)) }
    // Looked at again on coming back from the system's own question.
    LifecycleResumeEffect(Unit) {
        next = Setup.next(context)
        onPauseOrDispose {}
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        // Refused for good: Android asks no more, only its settings can.
        val asks = activity?.shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)
        if (!granted && asks == false) context.startActivity(notificationSettings(context))
        next = Setup.next(context)
    }
    AnimatedContent(next, label = "setup") { setup ->
        if (setup == null) return@AnimatedContent
        Surface(
            Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 10.dp),
            RoundedCornerShape(16.dp), MaterialTheme.colorScheme.surfaceContainerHigh,
        ) {
            Column(Modifier.padding(start = 16.dp, end = 12.dp, top = 14.dp, bottom = 6.dp)) {
                Text(setup.ask, style = MaterialTheme.typography.bodyMedium)
                Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(4.dp, Alignment.End), Alignment.CenterVertically) {
                    TextButton({
                        Setup.notNow(context, setup)
                        next = Setup.next(context)
                    }) { Text("Not Now") }
                    Button({
                        when {
                            setup == Setup.BATTERY -> context.startActivity(batteryQuestion(context))
                            Build.VERSION.SDK_INT >= 33 -> permission.launch(Manifest.permission.POST_NOTIFICATIONS)
                            else -> context.startActivity(notificationSettings(context))
                        }
                    }) { Text("Allow") }
                }
            }
        }
    }
}

private fun notificationSettings(context: Context) =
    Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)

// A chat app that cannot use Google's push is a case Android allows this for.
@SuppressLint("BatteryLife")
private fun batteryQuestion(context: Context) =
    Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.fromParts("package", context.packageName, null))
