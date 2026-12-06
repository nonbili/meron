package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Download
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import jp.nonbili.meron.shared.MessageAuthResult
import jp.nonbili.meron.shared.MessageSource
import kotlinx.coroutines.delay

/** How much of one source line goes in one row: a body on a single line
 *  (minified HTML) would otherwise be one row too long to lay out smoothly. */
private const val SOURCE_ROW_CHARS = 2_000

/**
 * "Show original": one message's raw source, fetched from the server after the
 * view is up. A summary of the headers people look a message up for, and how
 * the receiving server judged the sender, sits above the source.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MessageSourceDialog(
    view: MessageSourceView,
    onDismiss: () -> Unit,
    onRetry: () -> Unit,
    // False when the clipboard refused the text.
    onCopy: () -> Boolean,
    onSave: () -> Unit,
) {
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        var copied by remember { mutableStateOf(false) }
        LaunchedEffect(copied) {
            if (copied) {
                delay(1500)
                copied = false
            }
        }
        val source = view.source
        Scaffold(
            modifier = Modifier.fillMaxSize(),
            containerColor = MaterialTheme.colorScheme.background,
            topBar = {
                TopAppBar(
                    colors = canvasAppBarColors(),
                    title = {
                        Text(
                            view.message.subject.ifBlank { tr("threads.noSubject") },
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    navigationIcon = {
                        IconButton(onClick = onDismiss) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("buttons.back"))
                        }
                    },
                    actions = {
                        IconButton(
                            onClick = {
                                copied = onCopy()
                            },
                            enabled = source != null,
                        ) {
                            Icon(
                                if (copied) Icons.Filled.Check else Icons.Filled.ContentCopy,
                                contentDescription = tr(if (copied) "common.copied" else "common.copy"),
                            )
                        }
                        IconButton(onClick = onSave, enabled = source != null && !view.saving) {
                            Icon(Icons.Filled.Download, contentDescription = tr("chat.actions.saveAsEml"))
                        }
                    },
                )
            },
        ) { innerPadding ->
            val modifier = Modifier.fillMaxSize().padding(innerPadding)
            when {
                source != null -> {
                    Column(modifier) {
                        // Copy and save report here, above the source and in view however
                        // far it scrolls: the app's snackbar sits behind the dialog.
                        if (view.notice.isNotBlank()) {
                            Text(
                                view.notice,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                            )
                        }
                        SourceBody(source, Modifier.weight(1f))
                    }
                }

                view.loading -> {
                    Row(
                        modifier.padding(16.dp),
                        verticalAlignment = Alignment.Top,
                    ) {
                        CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp)
                        Spacer(Modifier.width(12.dp))
                        Text(
                            tr("source.loading"),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }

                else -> {
                    Column(modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(tr("source.failed"), style = MaterialTheme.typography.titleSmall)
                        if (view.error.isNotBlank()) {
                            SelectionContainer {
                                Text(
                                    view.error,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                        OutlinedButton(onClick = onRetry) { Text(tr("chat.retry")) }
                    }
                }
            }
        }
    }
}

@Composable
private fun SourceBody(
    source: MessageSource,
    modifier: Modifier,
) {
    val rows =
        remember(source) {
            source.source
                .lineSequence()
                .flatMap { line -> if (line.length <= SOURCE_ROW_CHARS) sequenceOf(line) else line.chunked(SOURCE_ROW_CHARS).asSequence() }
                .toList()
        }
    val listState = rememberLazyListState()
    val monospace = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace)
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    SelectionContainer(modifier) {
        LazyColumn(
            state = listState,
            modifier = Modifier.fillMaxSize().appScrollbar(listState),
        ) {
            item(key = "summary") { SourceSummary(source) }
            if (source.lossy) {
                item(key = "lossy") {
                    Text(
                        tr("source.lossy"),
                        style = MaterialTheme.typography.bodySmall,
                        color = secondary,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
            }
            if (source.truncated) {
                item(key = "truncated") {
                    Text(
                        tr(
                            "source.truncated",
                            mapOf("shown" to formatBytes(source.shown), "size" to formatBytes(source.size)),
                        ),
                        style = MaterialTheme.typography.bodySmall,
                        color = secondary,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
            }
            item(key = "gap") { Spacer(Modifier.padding(top = 8.dp)) }
            items(rows.size) { index ->
                // An empty row keeps its line's height.
                Text(
                    rows[index].ifEmpty { " " },
                    style = monospace,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                )
            }
            item(key = "end") { Spacer(Modifier.padding(bottom = 24.dp)) }
        }
    }
}

// Who sent it and when, and whether the receiving server believed the sender.
@Composable
private fun SourceSummary(source: MessageSource) {
    if (source.headers.isEmpty() && source.auth.isEmpty()) return
    Surface(
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 8.dp),
        shape = RoundedCornerShape(12.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            source.headers.forEach { header ->
                Column {
                    Text(
                        header.name,
                        style = MaterialTheme.typography.labelSmall,
                        fontWeight = FontWeight.Medium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(header.value, style = MaterialTheme.typography.bodySmall)
                }
            }
            if (source.auth.isNotEmpty()) {
                FlowRow(
                    modifier = Modifier.padding(top = if (source.headers.isEmpty()) 0.dp else 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    source.auth.forEach { AuthVerdict(it) }
                }
                // The verdicts are only as good as whoever wrote them; say who.
                if (source.authServer.isNotBlank()) {
                    Text(
                        tr("source.authBy", mapOf("server" to source.authServer)),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

// Neutral whatever the verdict: these are claims copied from the headers, not
// checks Meron made, and a green "pass" would read as one.
@Composable
private fun AuthVerdict(verdict: MessageAuthResult) {
    val domain = if (verdict.domain.isNotBlank()) " (${verdict.domain})" else ""
    Text(
        "${verdict.method.uppercase()}$domain: ${verdict.result}",
        style = MaterialTheme.typography.labelSmall,
        fontWeight = FontWeight.SemiBold,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier =
            Modifier
                .background(MaterialTheme.colorScheme.surfaceContainerHighest, RoundedCornerShape(50))
                .padding(horizontal = 10.dp, vertical = 3.dp),
    )
}
