package jp.nonbili.meron

import android.app.Activity
import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.AccountSummary
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Picks a widget's account and look, when it is placed and
 *  (Android 12+) whenever the user chooses to reconfigure it. Shared by the
 *  count and list widgets. */
class AndroidUnreadWidgetConfigureActivity : ComponentActivity() {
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
        val result = Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, appWidgetId)
        setResult(Activity.RESULT_OK, result)
        AndroidUnreadWidget.refreshAsync(this)

        val initial =
            WidgetSetup(
                scope = AndroidUnreadWidget.accountScope(this, appWidgetId),
                colors = AndroidUnreadWidget.colors(this, appWidgetId),
                textScale = AndroidUnreadWidget.textScale(this, appWidgetId),
                opacity = AndroidUnreadWidget.opacity(this, appWidgetId),
            )
        setContent {
            MaterialTheme(colorScheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) {
                Surface(modifier = Modifier.fillMaxSize()) {
                    val accounts by produceState(emptyList<AccountSummary>()) {
                        value = withContext(Dispatchers.IO) { AndroidUnreadWidget.listAccounts(applicationContext) }
                    }
                    WidgetSettings(accounts, initial) { setup ->
                        AndroidUnreadWidget.save(this, appWidgetId, setup.opacity, setup.scope, setup.colors, setup.textScale)
                        AndroidUnreadWidget.refreshAsync(this)
                        finish()
                    }
                }
            }
        }
    }
}

/** What the configure screen edits. */
private data class WidgetSetup(
    val scope: String,
    val colors: WidgetColors,
    val textScale: Int,
    val opacity: Int,
)

private val WidgetSetupSaver =
    listSaver<WidgetSetup, Any>(
        save = { listOf(it.scope, it.colors.storageValue, it.textScale, it.opacity) },
        restore = { WidgetSetup(it[0] as String, WidgetColors.fromStorage(it[1] as String), it[2] as Int, it[3] as Int) },
    )

@Composable
private fun WidgetSettings(
    accounts: List<AccountSummary>,
    initial: WidgetSetup,
    onDone: (WidgetSetup) -> Unit,
) {
    // Saveable, so turning the phone or switching dark mode mid-edit keeps what was changed.
    var setup by rememberSaveable(stateSaver = WidgetSetupSaver) { mutableStateOf(initial) }
    Column(
        modifier =
            Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .verticalScroll(rememberScrollState())
                .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text(stringResource(R.string.mobile_android_widget_name), style = MaterialTheme.typography.titleLarge)

        Text(stringResource(R.string.settings_account_account), style = MaterialTheme.typography.titleSmall)
        Column {
            WidgetRadioOption(stringResource(R.string.accounts_unified), selected = setup.scope == AndroidUnreadWidget.UNIFIED) {
                setup = setup.copy(scope = AndroidUnreadWidget.UNIFIED)
            }
            accounts.forEach { account ->
                WidgetRadioOption(account.displayName.ifBlank { account.email }, selected = setup.scope == account.id) {
                    setup = setup.copy(scope = account.id)
                }
            }
        }

        WidgetPreview(setup, modifier = Modifier.align(Alignment.CenterHorizontally))
        WidgetAppearanceOptions(
            colors = setup.colors,
            onColors = { setup = setup.copy(colors = it) },
            textScale = setup.textScale,
            onTextScale = { setup = setup.copy(textScale = it) },
            opacity = setup.opacity,
            onOpacity = { setup = setup.copy(opacity = it) },
        )
        Button(onClick = { onDone(setup) }, modifier = Modifier.align(Alignment.End)) {
            Text(stringResource(R.string.buttons_done))
        }
    }
}

/** The count widget as [setup] paints it in the system's current appearance. */
@Composable
private fun WidgetPreview(
    setup: WidgetSetup,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val dark = isSystemInDarkTheme()
    val palette = remember(setup.colors, dark) { WidgetStyle.of(context, setup.colors, setup.textScale).palette(dark) }
    Box(modifier = modifier.size(72.dp), contentAlignment = Alignment.Center) {
        Box(
            modifier =
                Modifier
                    .size(72.dp)
                    .clip(RoundedCornerShape(16.dp))
                    .background(Color(palette.background).copy(alpha = setup.opacity / 100f)),
        )
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Icon(
                painterResource(R.drawable.ic_stat_mail),
                contentDescription = null,
                tint = Color(palette.foreground),
                modifier = Modifier.size(24.dp),
            )
            Text(
                "3",
                color = Color(palette.foreground),
                fontSize = (18 * setup.textScale / 100f).sp,
                fontWeight = FontWeight.Bold,
            )
        }
    }
}
