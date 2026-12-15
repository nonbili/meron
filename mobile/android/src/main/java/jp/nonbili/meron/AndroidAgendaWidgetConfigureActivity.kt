package jp.nonbili.meron

import android.app.Activity
import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.roundToInt

/** Picks what the agenda widget lists and how, when it is placed and (Android
 *  12+) whenever the user chooses to reconfigure it. */
class AndroidAgendaWidgetConfigureActivity : ComponentActivity() {
    override fun attachBaseContext(newBase: Context) {
        super.attachBaseContext(localizedAppContext(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val appWidgetId =
            intent?.extras?.getInt(AppWidgetManager.EXTRA_APPWIDGET_ID, AppWidgetManager.INVALID_APPWIDGET_ID)
                ?: AppWidgetManager.INVALID_APPWIDGET_ID
        if (appWidgetId == AppWidgetManager.INVALID_APPWIDGET_ID) {
            finish()
            return
        }
        // Backing out still keeps the widget, at its current (or default)
        // settings: below Android 12 a cancelled result would remove it.
        setResult(Activity.RESULT_OK, Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, appWidgetId))
        AndroidUnreadWidget.refreshAsync(this)

        val initial = AndroidAgendaWidget.settings(this, appWidgetId)
        val allFeeds = getString(R.string.feeds_all_feeds)
        setContent {
            MaterialTheme(colorScheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) {
                Surface(modifier = Modifier.fillMaxSize()) {
                    val feedChoices by produceState(emptyList<AgendaFeedChoice>()) {
                        value = withContext(Dispatchers.IO) { AndroidAgendaWidget.feedChoices(applicationContext, allFeeds) }
                    }
                    AgendaSettingsScreen(initial, feedChoices) { settings ->
                        AndroidAgendaWidget.save(this, appWidgetId, settings)
                        AndroidUnreadWidget.refreshAsync(this)
                        finish()
                    }
                }
            }
        }
    }
}

@Composable
private fun AgendaSettingsScreen(
    initial: AgendaSettings,
    feedChoices: List<AgendaFeedChoice>,
    onDone: (AgendaSettings) -> Unit,
) {
    // Saveable, so turning the phone mid-edit keeps what was changed.
    var settings by rememberSaveable(stateSaver = AgendaSettingsSaver) { mutableStateOf(initial) }
    Column(
        modifier =
            Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .verticalScroll(rememberScrollState())
                .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(stringResource(R.string.mobile_android_agenda_widget_name), style = MaterialTheme.typography.titleLarge)

        Heading(stringResource(R.string.mobile_android_agenda_show))
        Column {
            CheckOption(stringResource(R.string.mobile_android_agenda_events), settings.events) { settings = settings.copy(events = it) }
            CheckOption(stringResource(R.string.mobile_android_agenda_tasks), settings.tasks) { settings = settings.copy(tasks = it) }
            CheckOption(stringResource(R.string.mobile_android_agenda_undated_tasks), settings.undatedTasks) {
                settings = settings.copy(undatedTasks = it)
            }
            CheckOption(stringResource(R.string.mobile_android_agenda_feeds), settings.feeds) { settings = settings.copy(feeds = it) }
        }

        if (settings.events || settings.tasks) {
            Heading(stringResource(R.string.mobile_android_agenda_range))
            Column {
                AGENDA_DAY_CHOICES.forEach { days ->
                    val label =
                        when (days) {
                            1 -> stringResource(R.string.calendar_today)
                            3 -> stringResource(R.string.mobile_android_agenda_range_three_days)
                            else -> stringResource(R.string.mobile_android_agenda_range_week)
                        }
                    RadioOption(label, settings.days == days) { settings = settings.copy(days = days) }
                }
            }
        }

        // Only once there is a choice to make: one RSS account with no
        // folders lists all its feeds either way.
        if (settings.feeds && feedChoices.size > 1) {
            Heading(stringResource(R.string.mobile_android_agenda_feed_source))
            Column {
                // A scope whose account or folder is gone shows as all feeds.
                val selected = settings.feedScope.takeIf { scope -> feedChoices.any { it.scope == scope } } ?: AGENDA_ALL_FEEDS
                feedChoices.forEach { choice ->
                    RadioOption(choice.label, selected == choice.scope) { settings = settings.copy(feedScope = choice.scope) }
                }
            }
        }

        Heading(stringResource(R.string.mobile_android_agenda_layout))
        Column {
            SwitchOption(stringResource(R.string.mobile_android_agenda_header), settings.header) { settings = settings.copy(header = it) }
            SwitchOption(stringResource(R.string.mobile_android_agenda_two_lines), settings.twoLines) { settings = settings.copy(twoLines = it) }
        }

        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.mobile_android_widget_opacity), modifier = Modifier.weight(1f))
            Text("${settings.opacity}%")
        }
        Slider(
            value = settings.opacity.toFloat(),
            onValueChange = { settings = settings.copy(opacity = it.roundToInt()) },
            valueRange = 0f..100f,
            steps = 19,
        )
        Button(onClick = { onDone(settings) }, modifier = Modifier.align(Alignment.End)) {
            Text(stringResource(R.string.buttons_done))
        }
    }
}

private val AgendaSettingsSaver = Saver<AgendaSettings, String>(save = { it.toJson() }, restore = ::agendaSettingsFromJson)

@Composable
private fun Heading(text: String) {
    Text(text, style = MaterialTheme.typography.titleSmall)
}

@Composable
private fun CheckOption(
    label: String,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
) {
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .toggleable(value = checked, role = Role.Checkbox, onValueChange = onChange)
                .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked = checked, onCheckedChange = null)
        Text(label, modifier = Modifier.padding(start = 12.dp))
    }
}

@Composable
private fun SwitchOption(
    label: String,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
) {
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .toggleable(value = checked, role = Role.Switch, onValueChange = onChange)
                .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = null)
    }
}

@Composable
private fun RadioOption(
    label: String,
    selected: Boolean,
    onSelect: () -> Unit,
) {
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .selectable(selected = selected, role = Role.RadioButton, onClick = onSelect)
                .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = null)
        Text(label, modifier = Modifier.padding(start = 12.dp))
    }
}
