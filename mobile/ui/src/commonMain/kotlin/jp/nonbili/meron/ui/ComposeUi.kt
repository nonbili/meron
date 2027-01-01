package jp.nonbili.meron.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.absoluteOffset
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.DriveFileMove
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.FilterList
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.OpenInFull
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.StarBorder
import androidx.compose.material.icons.filled.ViewKanban
import androidx.compose.material.icons.outlined.Drafts
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.rememberDrawerState
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.FocusState
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.min
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.PopupProperties
import jp.nonbili.meron.shared.AccountAliasParams
import jp.nonbili.meron.shared.AccountAliasesParams
import jp.nonbili.meron.shared.AccountAvatarParams
import jp.nonbili.meron.shared.AccountChatWallpaperParams
import jp.nonbili.meron.shared.AccountFlagParams
import jp.nonbili.meron.shared.AccountIdParams
import jp.nonbili.meron.shared.AccountMediaFileParams
import jp.nonbili.meron.shared.AccountNameParams
import jp.nonbili.meron.shared.AccountReorderParams
import jp.nonbili.meron.shared.AccountRssSyncIntervalParams
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.AddOAuthAccountParams
import jp.nonbili.meron.shared.AddPasswordAccountParams
import jp.nonbili.meron.shared.AddRssAccountParams
import jp.nonbili.meron.shared.AddRssFeedParams
import jp.nonbili.meron.shared.AttachmentReadParams
import jp.nonbili.meron.shared.AutodiscoverAccountParams
import jp.nonbili.meron.shared.ComposeDraft
import jp.nonbili.meron.shared.ContactSuggestParams
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.CopyThreadParams
import jp.nonbili.meron.shared.DiscardDraftParams
import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.ExchangeOAuthCodeParams
import jp.nonbili.meron.shared.ExportOpmlParams
import jp.nonbili.meron.shared.FolderCreateParams
import jp.nonbili.meron.shared.FolderListParams
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.ImportOpmlParams
import jp.nonbili.meron.shared.MarkAllReadParams
import jp.nonbili.meron.shared.MarkReadParams
import jp.nonbili.meron.shared.MarkStarredParams
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.MoveRssFeedParams
import jp.nonbili.meron.shared.MoveThreadParams
import jp.nonbili.meron.shared.RemoveRssFeedParams
import jp.nonbili.meron.shared.RssMarkReadParams
import jp.nonbili.meron.shared.RssMarkStarredParams
import jp.nonbili.meron.shared.RssThreadParams
import jp.nonbili.meron.shared.SendIdentity
import jp.nonbili.meron.shared.SharedMobileContract
import jp.nonbili.meron.shared.StarredItemSummary
import jp.nonbili.meron.shared.StorageUsage
import jp.nonbili.meron.shared.SyncMailParams
import jp.nonbili.meron.shared.SyncRssParams
import jp.nonbili.meron.shared.ThreadActionParams
import jp.nonbili.meron.shared.ThreadListParams
import jp.nonbili.meron.shared.ThreadReadParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSendIdentities
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.attachmentToDraftAttachment
import jp.nonbili.meron.shared.defaultOAuthRedirectUri
import jp.nonbili.meron.shared.detectReplyFromIdentity
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.folderIsTrash
import jp.nonbili.meron.shared.formatContactSuggestion
import jp.nonbili.meron.shared.formatSendIdentity
import jp.nonbili.meron.shared.forwardableAttachments
import jp.nonbili.meron.shared.isOAuthCallbackUrl
import jp.nonbili.meron.shared.isPotentialOAuthCallbackUrl
import jp.nonbili.meron.shared.joinRecipientEntries
import jp.nonbili.meron.shared.messageEditAsNewDraft
import jp.nonbili.meron.shared.messageForwardDraft
import jp.nonbili.meron.shared.newDraftMessageId
import jp.nonbili.meron.shared.normalizeRecipientInput
import jp.nonbili.meron.shared.ownAddressList
import jp.nonbili.meron.shared.parseAccountListResponse
import jp.nonbili.meron.shared.parseAttachmentDataResponse
import jp.nonbili.meron.shared.parseAutodiscoverResponse
import jp.nonbili.meron.shared.parseContactSuggestResponse
import jp.nonbili.meron.shared.parseFolderListResponse
import jp.nonbili.meron.shared.parseMailtoUrl
import jp.nonbili.meron.shared.parseMediaFileUrlResponse
import jp.nonbili.meron.shared.parseOAuthCallbackUrlForRedirect
import jp.nonbili.meron.shared.parseOpmlExportResponse
import jp.nonbili.meron.shared.parseOpmlImportCountResponse
import jp.nonbili.meron.shared.parseStarredItemsResponse
import jp.nonbili.meron.shared.parseStorageUsageResponse
import jp.nonbili.meron.shared.parseThreadListPage
import jp.nonbili.meron.shared.parseThreadListResponse
import jp.nonbili.meron.shared.parseThreadReadPage
import jp.nonbili.meron.shared.recipientTail
import jp.nonbili.meron.shared.replaceRecipientTail
import jp.nonbili.meron.shared.splitRecipientEntries
import jp.nonbili.meron.shared.threadIdIsRss
import jp.nonbili.meron.shared.toReplyMailParams
import jp.nonbili.meron.shared.toSaveDraftParams
import jp.nonbili.meron.shared.toSendMailParams
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.jetbrains.compose.resources.DrawableResource
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.roundToInt

private const val COMPOSE_AUTOSAVE_DELAY_MS = 3_000L

internal data class ComposeAutosaveSnapshot(
    val selectedFromKey: String,
    val to: String,
    val cc: String,
    val bcc: String,
    val subject: String,
    val body: String,
    val attachments: List<DraftAttachment>,
    val replyTo: String = "",
)

internal fun composeAutosaveSnapshot(
    selectedFromKey: String,
    to: String,
    cc: String,
    bcc: String,
    subject: String,
    body: String,
    attachments: List<DraftAttachment>,
    replyTo: String = "",
): ComposeAutosaveSnapshot? {
    val hasContent =
        to.isNotBlank() || cc.isNotBlank() || bcc.isNotBlank() || replyTo.isNotBlank() ||
            subject.isNotBlank() || body.isNotBlank() || attachments.isNotEmpty()
    if (!hasContent) return null
    return ComposeAutosaveSnapshot(
        selectedFromKey = selectedFromKey,
        to = to,
        cc = cc,
        bcc = bcc,
        subject = subject,
        body = body,
        attachments = attachments,
        replyTo = replyTo,
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ComposeScreen(
    sendIdentities: List<SendIdentity>,
    selectedFromKey: String,
    onFromChange: (String) -> Unit,
    to: String,
    onToChange: (String) -> Unit,
    cc: String,
    onCcChange: (String) -> Unit,
    bcc: String,
    onBccChange: (String) -> Unit,
    replyTo: String,
    onReplyToChange: (String) -> Unit,
    /** The account sets a Reply-To, so its field stays once emptied. */
    offersReplyTo: Boolean,
    subject: String,
    onSubjectChange: (String) -> Unit,
    body: String,
    onBodyChange: (String) -> Unit,
    hasFoldedQuote: Boolean,
    onExpandQuote: () -> Unit,
    onRemoveQuote: () -> Unit,
    attachments: List<DraftAttachment>,
    recipientSuggestionField: String,
    recipientSuggestions: List<ContactSuggestion>,
    onRecipientFocus: (field: String, value: String) -> Unit,
    onAcceptRecipientSuggestion: (field: String, contact: ContactSuggestion) -> Unit,
    onAttach: () -> Unit,
    onClearAttachments: () -> Unit,
    onRemoveAttachment: (DraftAttachment) -> Unit,
    sendShortcutMode: SendShortcutMode,
    onSaveDraft: () -> Unit,
    onAutoSaveDraft: () -> Unit,
    onDiscardDraft: () -> Unit,
    onSend: () -> Unit,
    onBack: () -> Unit,
    sending: Boolean = false,
    onSchedule: (() -> Unit)? = null,
    snackbarHost: @Composable () -> Unit = {},
    voiceNote: VoiceNoteInput? = null,
) {
    voiceNote?.let { VoiceNoteEffects(it) }
    val recording = voiceNote?.notes?.recording == true
    var confirmDiscard by remember { mutableStateOf(false) }
    var overflowOpen by remember { mutableStateOf(false) }
    var showCcBcc by remember { mutableStateOf(cc.isNotBlank() || bcc.isNotBlank()) }
    // Another From can bring addresses of its own, which must not go unseen.
    val hasCcBcc = cc.isNotBlank() || bcc.isNotBlank()
    LaunchedEffect(hasCcBcc) { if (hasCcBcc) showCcBcc = true }
    var replyToShown by remember { mutableStateOf(false) }
    LaunchedEffect(replyTo.isNotBlank()) { if (replyTo.isNotBlank()) replyToShown = true }
    val showReplyTo = offersReplyTo || replyToShown || replyTo.isNotBlank()
    val fromLabel = tr("composer.fields.from")
    val toLabel = tr("composer.fields.to")
    val ccLabel = tr("composer.fields.cc")
    val bccLabel = tr("composer.fields.bcc")
    val replyToLabel = tr("chat.replyTo")
    val subjectLabel = tr("composer.fields.subject")
    val labelWidth =
        rememberLabelColumnWidth(
            listOfNotNull(
                fromLabel.takeIf { sendIdentities.size > 1 },
                toLabel,
                ccLabel.takeIf { showCcBcc },
                bccLabel.takeIf { showCcBcc },
                replyToLabel.takeIf { showReplyTo },
                subjectLabel,
            ),
            MaterialTheme.typography.bodyMedium,
        )
    val fields by rememberUpdatedState(mapOf("to" to to, "cc" to cc, "bcc" to bcc))
    val fieldSetters by rememberUpdatedState(mapOf("to" to onToChange, "cc" to onCcChange, "bcc" to onBccChange))
    // Cc and Bcc opened for a chip being dragged, to fold away again if it
    // landed elsewhere.
    var ccBccOpenedForDrag by remember { mutableStateOf(false) }
    val recipientDrag =
        remember {
            RecipientDragState(
                onMove = { chip, into ->
                    moveRecipient(fields, chip, into)?.forEach { (field, value) -> fieldSetters[field]?.invoke(value) }
                    if (into != "to") {
                        // Moved there from the chip's menu, the field shows.
                        showCcBcc = true
                        ccBccOpenedForDrag = false
                    }
                },
                onDragChanged = { dragging ->
                    if (dragging && !showCcBcc) {
                        showCcBcc = true
                        ccBccOpenedForDrag = true
                    } else if (!dragging && ccBccOpenedForDrag) {
                        ccBccOpenedForDrag = false
                        if (fields["cc"].isNullOrBlank() && fields["bcc"].isNullOrBlank()) showCcBcc = false
                    }
                },
            )
        }
    var composeOrigin by remember { mutableStateOf(Offset.Zero) }
    val hasContent =
        to.isNotBlank() || cc.isNotBlank() || bcc.isNotBlank() || replyTo.isNotBlank() ||
            subject.isNotBlank() || body.isNotBlank() || attachments.isNotEmpty() || recording
    val autosaveSnapshot =
        remember(selectedFromKey, to, cc, bcc, replyTo, subject, body, attachments) {
            composeAutosaveSnapshot(
                selectedFromKey = selectedFromKey,
                to = to,
                cc = cc,
                bcc = bcc,
                subject = subject,
                body = body,
                attachments = attachments,
                replyTo = replyTo,
            )
        }
    var autosaveInitialized by remember { mutableStateOf(false) }
    var lastAutosavedSnapshot by remember { mutableStateOf<ComposeAutosaveSnapshot?>(null) }

    LaunchedEffect(autosaveSnapshot) {
        if (!autosaveInitialized) {
            autosaveInitialized = true
            lastAutosavedSnapshot = autosaveSnapshot
            return@LaunchedEffect
        }
        val snapshot = autosaveSnapshot ?: return@LaunchedEffect
        if (snapshot == lastAutosavedSnapshot) return@LaunchedEffect
        delay(COMPOSE_AUTOSAVE_DELAY_MS)
        if (snapshot != lastAutosavedSnapshot) {
            onAutoSaveDraft()
            lastAutosavedSnapshot = snapshot
        }
    }

    if (confirmDiscard) {
        MeronAlertDialog(
            onDismissRequest = { confirmDiscard = false },
            title = { Text(tr("mobile.compose.discardDraftTitle")) },
            text = { Text(tr("mobile.compose.discardDraftText")) },
            confirmButton = {
                TextButton(onClick = {
                    confirmDiscard = false
                    onDiscardDraft()
                }) {
                    Text(tr("buttons.discard"), color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmDiscard = false }) { Text(tr("mobile.compose.keepEditing")) }
            },
        )
    }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        // Render status snackbars here too — without a host on this screen,
        // send/draft failures would queue up and only appear after navigating
        // back to the thread list.
        snackbarHost = snackbarHost,
        bottomBar = {
            if (recording) {
                VoiceNoteStrip(
                    voiceNote.notes,
                    Modifier
                        .fillMaxWidth()
                        .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.ime))
                        .padding(horizontal = 8.dp, vertical = 4.dp),
                )
            }
        },
        topBar = {
            TopAppBar(
                colors = canvasAppBarColors(),
                // No title: the editor says what it is, and the bar holds up to
                // four actions, which left a title cut to a few letters.
                title = {},
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.Filled.Close, contentDescription = tr("buttons.discard"))
                    }
                },
                actions = {
                    ComposeEncryptionControl()
                    IconButton(onClick = onAttach) {
                        Icon(Icons.Filled.AttachFile, contentDescription = tr("composer.actions.attachFiles"))
                    }
                    val sendEnabled = to.isNotBlank() && !sending && !recording
                    val sendingDescription = tr("composer.status.sending")
                    IconButton(onClick = onSend, enabled = sendEnabled) {
                        if (sending) {
                            CircularProgressIndicator(
                                modifier =
                                    Modifier
                                        .size(20.dp)
                                        .semantics { contentDescription = sendingDescription },
                                color = MaterialTheme.colorScheme.primary,
                                strokeWidth = 2.dp,
                            )
                        } else {
                            Icon(
                                Icons.AutoMirrored.Filled.Send,
                                contentDescription = tr("buttons.send"),
                                tint = if (sendEnabled) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f),
                            )
                        }
                    }
                    Box {
                        IconButton(onClick = { overflowOpen = true }) {
                            Icon(Icons.Filled.MoreVert, contentDescription = tr("common.more"))
                        }
                        MeronDropdownMenu(expanded = overflowOpen, onDismissRequest = { overflowOpen = false }) {
                            if (voiceNote != null) {
                                VoiceNoteMenuItem(enabled = !sending && !recording) {
                                    overflowOpen = false
                                    voiceNote.start()
                                }
                            }
                            onSchedule?.let { schedule ->
                                DropdownMenuItem(
                                    text = { Text(scheduledText("sendLater")) },
                                    enabled = sendEnabled,
                                    onClick = {
                                        overflowOpen = false
                                        schedule()
                                    },
                                )
                            }
                            DropdownMenuItem(
                                text = { Text(tr("composer.actions.saveDraft")) },
                                leadingIcon = { Icon(Icons.Outlined.Drafts, contentDescription = null) },
                                onClick = {
                                    overflowOpen = false
                                    onSaveDraft()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(tr("chat.actions.discardDraft"), color = MaterialTheme.colorScheme.error) },
                                leadingIcon = { Icon(Icons.Filled.Delete, contentDescription = null, tint = MaterialTheme.colorScheme.error) },
                                onClick = {
                                    overflowOpen = false
                                    if (hasContent) confirmDiscard = true else onDiscardDraft()
                                },
                            )
                        }
                    }
                },
            )
        },
    ) { innerPadding ->
        BoxWithConstraints(
            Modifier
                .fillMaxSize()
                .background(MaterialTheme.colorScheme.background)
                .padding(innerPadding)
                .consumeWindowInsets(innerPadding)
                .imePadding()
                .onGloballyPositioned { composeOrigin = it.positionInRoot() },
        ) {
            CompositionLocalProvider(LocalRecipientDrag provides recipientDrag) {
                val optionalFieldsHeight = (if (sendIdentities.size > 1) 56 else 0) + (if (showCcBcc) 128 else 0) + (if (showReplyTo) 48 else 0)
                val attachmentHeight = attachments.size * 64 + (if (attachments.isNotEmpty()) 16 else 0) + (if (attachments.size > 1) 48 else 0)
                // With a folded quote the body only grows with what is typed, so the
                // quote's dots sit right under the text rather than below an empty box.
                val bodyMinHeight =
                    if (hasFoldedQuote) {
                        96.dp
                    } else {
                        max(
                            280f,
                            maxHeight.value - optionalFieldsHeight - attachmentHeight - 220f,
                        ).dp
                    }
                val bodyScrollState = rememberScrollState()
                // The message is what the screen is for: a size up from the header fields.
                val bodyTextStyle = MaterialTheme.typography.bodyMedium.copy(fontSize = 16.sp, lineHeight = 24.sp)
                // A label column too wide for a narrow screen, at a large font scale,
                // would squeeze the inputs away: past a share of the row its labels
                // wrap between words instead.
                val fieldLabelWidth = min(labelWidth, maxWidth * 0.35f)
                Column(
                    Modifier
                        .fillMaxSize()
                        .appScrollbar(bodyScrollState)
                        .verticalScroll(bodyScrollState),
                ) {
                    if (sendIdentities.size > 1) {
                        FromIdentitySelector(
                            identities = sendIdentities,
                            selectedKey = selectedFromKey,
                            onSelect = onFromChange,
                            labelWidth = fieldLabelWidth,
                        )
                    }
                    ComposeField(
                        value = to,
                        onChange = onToChange,
                        label = toLabel,
                        field = "to",
                        suggestions = if (recipientSuggestionField == "to") recipientSuggestions else emptyList(),
                        onFocus = onRecipientFocus,
                        onAcceptSuggestion = onAcceptRecipientSuggestion,
                        trailingContent = {
                            if (!showCcBcc) {
                                Text(
                                    text = tr("composer.actions.ccBcc"),
                                    style = MaterialTheme.typography.labelLarge,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier =
                                        Modifier
                                            .clip(RoundedCornerShape(8.dp))
                                            .clickable { showCcBcc = true }
                                            .padding(horizontal = 8.dp, vertical = 14.dp),
                                )
                            } else if (cc.isBlank() && bcc.isBlank()) {
                                // Empty Cc and Bcc rows fold away again.
                                IconButton(onClick = { showCcBcc = false }) {
                                    Icon(
                                        imageVector = Icons.Filled.KeyboardArrowUp,
                                        contentDescription = tr("composer.actions.hideCcBcc"),
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        },
                        labelWidth = fieldLabelWidth,
                    )
                    if (showCcBcc) {
                        ComposeField(
                            value = cc,
                            onChange = onCcChange,
                            label = ccLabel,
                            field = "cc",
                            suggestions = if (recipientSuggestionField == "cc") recipientSuggestions else emptyList(),
                            onFocus = onRecipientFocus,
                            onAcceptSuggestion = onAcceptRecipientSuggestion,
                            labelWidth = fieldLabelWidth,
                        )
                        ComposeField(
                            value = bcc,
                            onChange = onBccChange,
                            label = bccLabel,
                            field = "bcc",
                            suggestions = if (recipientSuggestionField == "bcc") recipientSuggestions else emptyList(),
                            onFocus = onRecipientFocus,
                            onAcceptSuggestion = onAcceptRecipientSuggestion,
                            labelWidth = fieldLabelWidth,
                        )
                    }
                    if (showReplyTo) {
                        ComposeField(
                            value = replyTo,
                            onChange = onReplyToChange,
                            label = replyToLabel,
                            labelWidth = fieldLabelWidth,
                        )
                    }
                    ComposeField(
                        value = subject,
                        onChange = onSubjectChange,
                        label = subjectLabel,
                        labelWidth = fieldLabelWidth,
                    )
                    TextField(
                        value = body,
                        onValueChange = onBodyChange,
                        placeholder = { Text(tr("composer.placeholders.message"), style = bodyTextStyle) },
                        keyboardOptions = nativeTextKeyboardOptions,
                        colors =
                            TextFieldDefaults.colors(
                                focusedContainerColor = Color.Transparent,
                                unfocusedContainerColor = Color.Transparent,
                                disabledContainerColor = Color.Transparent,
                                focusedIndicatorColor = Color.Transparent,
                                unfocusedIndicatorColor = Color.Transparent,
                                disabledIndicatorColor = Color.Transparent,
                            ),
                        textStyle = bodyTextStyle,
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .heightIn(min = bodyMinHeight)
                                .onPreviewKeyEvent { event ->
                                    if (shouldSendFromEditor(event, sendShortcutMode)) {
                                        if (!recording) onSend()
                                        true
                                    } else {
                                        false
                                    }
                                },
                    )
                    if (hasFoldedQuote) {
                        FoldedQuoteChip(onExpand = onExpandQuote, onRemove = onRemoveQuote)
                    }
                    if (attachments.isNotEmpty()) {
                        Column(
                            modifier =
                                Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 16.dp, vertical = 8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            attachments.forEach { attachment ->
                                Surface(
                                    shape = RoundedCornerShape(12.dp),
                                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                                    border =
                                        androidx.compose.foundation.BorderStroke(
                                            0.5.dp,
                                            MaterialTheme.colorScheme.outlineVariant,
                                        ),
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Row(
                                        modifier = Modifier.heightIn(min = 56.dp).padding(start = 12.dp, end = 4.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    ) {
                                        Box(
                                            modifier =
                                                Modifier
                                                    .size(36.dp)
                                                    .background(MaterialTheme.colorScheme.secondaryContainer, CircleShape),
                                            contentAlignment = Alignment.Center,
                                        ) {
                                            Icon(
                                                imageVector = Icons.Filled.AttachFile,
                                                contentDescription = null,
                                                modifier = Modifier.size(18.dp),
                                                tint = MaterialTheme.colorScheme.onSecondaryContainer,
                                            )
                                        }
                                        Column(Modifier.weight(1f)) {
                                            Text(
                                                text = attachment.displayName,
                                                style = MaterialTheme.typography.bodyMedium,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            Text(
                                                text = formatBytes(attachment.sizeBytes),
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                                maxLines = 1,
                                            )
                                        }
                                        IconButton(onClick = { onRemoveAttachment(attachment) }) {
                                            Icon(
                                                imageVector = Icons.Filled.Close,
                                                contentDescription = tr("composer.actions.removeAttachment"),
                                                modifier = Modifier.size(20.dp),
                                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                            )
                                        }
                                    }
                                }
                            }
                            if (attachments.size > 1) {
                                TextButton(
                                    onClick = onClearAttachments,
                                    modifier = Modifier.align(Alignment.Start),
                                ) {
                                    Text(tr("mobile.compose.clearAttachments"))
                                }
                            }
                        }
                    }
                }
                // The chip being dragged, under the finger where it was picked up.
                recipientDrag.dragged?.let { chip ->
                    val at = recipientDrag.pointer - recipientDrag.grab - composeOrigin
                    Box(
                        Modifier
                            .absoluteOffset { IntOffset(at.x.roundToInt(), at.y.roundToInt()) }
                            .graphicsLayer {
                                scaleX = 1.05f
                                scaleY = 1.05f
                                shadowElevation = 6.dp.toPx()
                                shape = RoundedCornerShape(14.dp)
                                clip = true
                            },
                    ) {
                        RecipientChipFace(recipient = chip.entry, selected = true)
                    }
                }
            }
        }
    }
}

internal fun parseRecipients(value: String): Pair<List<String>, String> {
    if (value.isEmpty()) return Pair(emptyList(), "")
    // Quote/bracket-aware split so a quoted display name ("Doe, Jane" <j@x>)
    // stays one recipient instead of becoming two chips.
    val parts = splitRecipientEntries(value)
    if (parts.size <= 1) {
        return Pair(emptyList(), value)
    }
    val completed =
        parts
            .subList(0, parts.size - 1)
            .map { it.trim() }
            .filter { it.isNotEmpty() }
    val activeInput = parts.last().trimStart()
    return Pair(completed, activeInput)
}

private fun getAvatarColor(identifier: String): Color {
    val colors =
        listOf(
            Color(0xFFC2185B),
            Color(0xFF7B1FA2),
            Color(0xFF512DA8),
            Color(0xFF303F9F),
            Color(0xFF1976D2),
            Color(0xFF00796B),
            Color(0xFF388E3C),
            Color(0xFFF57C00),
            Color(0xFF5D4037),
            Color(0xFF455A64),
        )
    val hash = identifier.hashCode()
    val index = abs(hash) % colors.size
    return colors[index]
}

internal fun parseEmailRecipient(recipient: String): Pair<String, String> {
    val trimmed = recipient.trim()
    if (trimmed.contains("<") && trimmed.endsWith(">")) {
        // Strip the quotes a quoted display name carries so the chip shows
        // `Doe, Jane`, not `"Doe, Jane"`.
        val name =
            trimmed
                .substringBefore("<")
                .trim()
                .removeSurrounding("\"")
                .replace("\\\"", "\"")
                .replace("\\\\", "\\")
                .trim()
        val email = trimmed.substringAfter("<").removeSuffix(">").trim()
        return Pair(name, email)
    }
    if (trimmed.contains("(") && trimmed.endsWith(")")) {
        val email = trimmed.substringBefore("(").trim()
        val name = trimmed.substringAfter("(").removeSuffix(")").trim()
        return Pair(name, email)
    }
    return Pair("", trimmed)
}

/** The field's value once its last chip is gone; the token being typed stays. */
internal fun withoutLastRecipient(
    completed: List<String>,
    activeInput: String,
): String {
    val remaining = completed.dropLast(1)
    return if (remaining.isEmpty()) activeInput else joinRecipientEntries(remaining + activeInput)
}

/**
 * An invisible character kept ahead of the typed token while the field has
 * chips. A soft keyboard deleting at the start of an empty editor tells the app
 * nothing (only some send a key event), so there has to be something for it to
 * delete: losing this character is the backspace that reaches the chips.
 */
internal const val CHIP_BACKSPACE_SENTINEL = "\u200B"

/** Whether an edit from [old] to [new] deleted the sentinel and nothing else. */
internal fun isBackspaceIntoChips(
    old: String,
    new: String,
): Boolean = old.startsWith(CHIP_BACKSPACE_SENTINEL) && new == old.removePrefix(CHIP_BACKSPACE_SENTINEL)

/** A recipient chip as it looks: its avatar initial and name or address. */
@Composable
internal fun RecipientChipFace(
    recipient: String,
    selected: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val (name, email) = remember(recipient) { parseEmailRecipient(recipient) }
    val displayName = if (name.isNotEmpty()) name else email
    val initials = if (displayName.isNotEmpty()) displayName.take(1).uppercase() else "?"
    // No address at all, which most servers refuse.
    val incomplete = "@" !in email
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = if (selected) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surface,
        border =
            androidx.compose.foundation.BorderStroke(
                1.dp,
                if (incomplete) {
                    MaterialTheme.colorScheme.error
                } else if (selected) {
                    MaterialTheme.colorScheme.primary
                } else {
                    MaterialTheme.colorScheme.outlineVariant
                },
            ),
        // Taller with large text.
        modifier = modifier.heightIn(min = 28.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.padding(start = 3.dp, end = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Box(
                modifier =
                    Modifier
                        .size(22.dp)
                        .background(getAvatarColor(email), CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = initials,
                    color = Color.White,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp,
                )
            }
            Text(
                text = displayName,
                style = MaterialTheme.typography.bodyMedium,
                color =
                    if (incomplete) {
                        MaterialTheme.colorScheme.error
                    } else if (selected) {
                        MaterialTheme.colorScheme.onSecondaryContainer
                    } else {
                        MaterialTheme.colorScheme.onSurface
                    },
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
internal fun RecipientChip(
    recipient: String,
    onDelete: () -> Unit,
    selected: Boolean = false,
    /** Which chip this is, for dragging it or moving it to another field. */
    chip: DraggedRecipient? = null,
) {
    val (name, email) = remember(recipient) { parseEmailRecipient(recipient) }
    val displayName = if (name.isNotEmpty()) name else email
    val initials = if (displayName.isNotEmpty()) displayName.take(1).uppercase() else "?"
    var menuExpanded by remember { mutableStateOf(false) }
    val clipboardManager = LocalClipboardManager.current
    val drag = LocalRecipientDrag.current.takeIf { chip != null && chip.field in RECIPIENT_FIELDS }
    val haptics = LocalHapticFeedback.current
    var coordinates by remember { mutableStateOf<LayoutCoordinates?>(null) }
    val current by rememberUpdatedState(chip)
    val lifted = drag != null && drag.dragged == chip

    Box {
        RecipientChipFace(
            recipient = recipient,
            selected = selected,
            modifier =
                Modifier
                    .onGloballyPositioned { coordinates = it }
                    // Left behind faintly while it is carried elsewhere.
                    .alpha(if (lifted) 0.35f else 1f)
                    .clip(RoundedCornerShape(14.dp))
                    .then(
                        if (drag == null) {
                            Modifier
                        } else {
                            // A long press picks the chip up, to drop on To, Cc or Bcc.
                            Modifier.pointerInput(drag) {
                                detectDragGesturesAfterLongPress(
                                    onDragStart = { offset ->
                                        val picked = current ?: return@detectDragGesturesAfterLongPress
                                        val origin = coordinates?.positionInRoot() ?: Offset.Zero
                                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                                        drag.start(picked, origin + offset, offset)
                                    },
                                    onDragEnd = { drag.drop() },
                                    onDragCancel = { drag.cancel() },
                                ) { change, amount ->
                                    change.consume()
                                    drag.moveBy(amount)
                                }
                            }
                        },
                    ).clickable { menuExpanded = true },
        )

        MeronDropdownMenu(
            expanded = menuExpanded,
            onDismissRequest = { menuExpanded = false },
            modifier =
                Modifier
                    .width(280.dp)
                    .background(MaterialTheme.colorScheme.surfaceContainerHigh),
        ) {
            Column(
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .padding(vertical = 8.dp),
            ) {
                Row(
                    modifier =
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 16.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Box(
                        modifier =
                            Modifier
                                .size(40.dp)
                                .background(getAvatarColor(email), CircleShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = initials,
                            color = Color.White,
                            fontWeight = FontWeight.Bold,
                            fontSize = 16.sp,
                        )
                    }
                    Column {
                        if (name.isNotEmpty()) {
                            Text(
                                text = name,
                                style = MaterialTheme.typography.bodyLarge,
                                fontWeight = FontWeight.Bold,
                                color = MaterialTheme.colorScheme.onSurface,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Text(
                            text = email,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }

                HorizontalDivider(
                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                    thickness = 0.5.dp,
                    modifier = Modifier.padding(vertical = 4.dp),
                )

                DropdownMenuItem(
                    text = {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.ContentCopy,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(20.dp),
                            )
                            Text(
                                text = tr("common.copy"),
                                style = MaterialTheme.typography.bodyMedium,
                            )
                        }
                    },
                    onClick = {
                        clipboardManager.setText(AnnotatedString(email))
                        menuExpanded = false
                    },
                )

                if (drag != null && chip != null) {
                    RECIPIENT_FIELDS.filter { it != chip.field }.forEach { field ->
                        DropdownMenuItem(
                            text = {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.AutoMirrored.Filled.DriveFileMove,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.size(20.dp),
                                    )
                                    Text(
                                        text = tr("composer.actions.moveRecipient", mapOf("field" to tr("composer.fields.$field"))),
                                        style = MaterialTheme.typography.bodyMedium,
                                    )
                                }
                            },
                            onClick = {
                                menuExpanded = false
                                drag.onMove(chip, field)
                            },
                        )
                    }
                }

                HorizontalDivider(
                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f),
                    thickness = 0.5.dp,
                    modifier = Modifier.padding(vertical = 4.dp),
                )

                DropdownMenuItem(
                    text = {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Delete,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.error,
                                modifier = Modifier.size(20.dp),
                            )
                            Text(
                                text = tr("buttons.delete"),
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.error,
                            )
                        }
                    },
                    onClick = {
                        onDelete()
                        menuExpanded = false
                    },
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RecipientChipsInput(
    value: String,
    onChange: (String) -> Unit,
    field: String = "",
    placeholder: String,
    keyboardOptions: KeyboardOptions,
    onFocusChanged: (FocusState) -> Unit,
    isFocused: Boolean,
    focusRequester: FocusRequester = remember { FocusRequester() },
) {
    val (completed, activeInput) = remember(value) { parseRecipients(value) }
    var initialized by remember { mutableStateOf(false) }

    // Maintain local TextFieldValue state for correct cursor positioning
    var activeInputState by remember { mutableStateOf(TextFieldValue("")) }

    // Backspace in an empty input first marks the last chip, and only a second
    // one removes it, so a stray press cannot drop a recipient.
    var lastChipMarked by remember { mutableStateOf(false) }
    val lastChipSelected = lastChipMarked && isFocused && activeInput.isEmpty()
    val sentinel = if (completed.isEmpty()) "" else CHIP_BACKSPACE_SENTINEL
    val backspaceIntoChips = {
        if (lastChipSelected) {
            lastChipMarked = false
            onChange(withoutLastRecipient(completed, activeInput))
        } else {
            lastChipMarked = true
        }
    }

    // Keep activeInputState in sync with parent activeInput changes (e.g. initial reply, suggestion click, or backspace deletion)
    LaunchedEffect(activeInput, sentinel) {
        if (sentinel + activeInput != activeInputState.text) {
            activeInputState =
                TextFieldValue(
                    text = sentinel + activeInput,
                    selection = TextRange(sentinel.length + activeInput.length),
                )
        }
    }

    LaunchedEffect(value) {
        if (!initialized) {
            initialized = true
            if (value.isNotEmpty() && !value.trim().endsWith(",")) {
                onChange(joinRecipientEntries(splitRecipientEntries(value).map { it.trim() }.filter { it.isNotEmpty() } + ""))
            }
        }
    }

    FlowRow(
        modifier =
            Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                ) { focusRequester.requestFocus() }
                .padding(vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
    ) {
        completed.forEachIndexed { index, recipient ->
            RecipientChip(
                recipient = recipient,
                chip = DraggedRecipient(field, index, recipient),
                selected = lastChipSelected && index == completed.lastIndex,
                onDelete = {
                    lastChipMarked = false
                    val newCompleted = completed.filter { it != recipient }
                    val newValue =
                        if (newCompleted.isEmpty()) {
                            activeInput
                        } else {
                            joinRecipientEntries(newCompleted + activeInput)
                        }
                    onChange(newValue)
                },
            )
        }

        BasicTextField(
            value = activeInputState,
            onValueChange = { newActiveState ->
                val previous = activeInputState
                if (sentinel.isNotEmpty() && isBackspaceIntoChips(previous.text, newActiveState.text)) {
                    // Not an edit: the sentinel stays, with the cursor after it.
                    activeInputState = TextFieldValue(previous.text, TextRange(sentinel.length))
                    if (previous.text == sentinel) backspaceIntoChips()
                    return@BasicTextField
                }
                val typed = newActiveState.text.replace(CHIP_BACKSPACE_SENTINEL, "")
                if (typed != previous.text.removePrefix(sentinel)) lastChipMarked = false
                // Update local state immediately to preserve cursor position,
                // which never goes ahead of the sentinel.
                val current =
                    if (newActiveState.text == sentinel + typed) {
                        val selection = newActiveState.selection
                        if (selection.min >= sentinel.length) {
                            newActiveState
                        } else {
                            newActiveState.copy(
                                selection =
                                    TextRange(
                                        selection.start.coerceAtLeast(sentinel.length),
                                        selection.end.coerceAtLeast(sentinel.length),
                                    ),
                            )
                        }
                    } else {
                        TextFieldValue(sentinel + typed, TextRange(sentinel.length + typed.length))
                    }
                activeInputState = current

                val newActiveText = normalizeRecipientInput(typed)
                val committedValue =
                    if (completed.isEmpty()) {
                        newActiveText
                    } else {
                        joinRecipientEntries(completed + splitRecipientEntries(newActiveText))
                    }
                // Update synchronously even when the parsed tail remains empty:
                // LaunchedEffect(activeInput) would not rerun in that case.
                val (nextCompleted, nextActive) = parseRecipients(committedValue)
                val nextText = (if (nextCompleted.isEmpty()) "" else CHIP_BACKSPACE_SENTINEL) + nextActive
                if (nextText != current.text) {
                    activeInputState = TextFieldValue(nextText, TextRange(nextText.length))
                }
                onChange(committedValue)
            },
            keyboardOptions = keyboardOptions,
            textStyle = MaterialTheme.typography.bodyMedium.copy(color = MaterialTheme.colorScheme.onSurface),
            cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
            modifier =
                Modifier
// Room to type in while writing. At rest after chips the
                    // empty input is pinned narrow, or a text field's built-in
                    // minimum width would claim a line of its own.
                    .then(if (isFocused || completed.isEmpty()) Modifier.widthIn(min = 64.dp) else Modifier.width(2.dp))
                    .align(Alignment.CenterVertically)
                    .focusRequester(focusRequester)
                    .onPreviewKeyEvent { event ->
                        // A hardware keyboard, and the soft ones that send keys.
                        if (event.key != Key.Backspace || activeInputState.text != sentinel || completed.isEmpty()) {
                            return@onPreviewKeyEvent false
                        }
                        if (event.type == KeyEventType.KeyDown) backspaceIntoChips()
                        true
                    }.onFocusChanged { focusState ->
                        if (!focusState.isFocused) lastChipMarked = false
                        if (!focusState.isFocused && activeInput.trim().isNotEmpty()) {
                            onChange(joinRecipientEntries(completed + activeInput.trim() + ""))
                        }
                        onFocusChanged(focusState)
                    },
            decorationBox = { innerTextField ->
                Box(
                    modifier = Modifier.padding(vertical = 6.dp),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    if (activeInput.isEmpty() && completed.isEmpty() && placeholder.isNotEmpty()) {
                        Text(
                            text = placeholder,
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
                        )
                    }
                    innerTextField()
                }
            },
        )
    }
}

@Composable
internal fun FromIdentitySelector(
    identities: List<SendIdentity>,
    selectedKey: String,
    onSelect: (String) -> Unit,
    labelWidth: Dp = 0.dp,
) {
    var expanded by remember { mutableStateOf(false) }
    val selected = identities.firstOrNull { identityKey(it) == selectedKey } ?: identities.firstOrNull()
    Box {
        Row(
            modifier =
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .clickable { expanded = true }
                    .padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = tr("composer.fields.from"),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = if (labelWidth > 0.dp) Modifier.width(labelWidth) else Modifier,
            )
            Box(modifier = Modifier.weight(1f)) {
                Text(
                    text = selected?.let { formatSendIdentity(it) } ?: tr("mobile.compose.selectSender"),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.fillMaxWidth(),
                )
                MeronDropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                    identities.forEach { identity ->
                        DropdownMenuItem(
                            text = {
                                Text(
                                    formatSendIdentity(identity),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
                            onClick = {
                                onSelect(identityKey(identity))
                                expanded = false
                            },
                        )
                    }
                }
            }
            Icon(
                imageVector = Icons.Filled.ArrowDropDown,
                contentDescription = tr("composer.actions.chooseSendAddress"),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(end = 12.dp),
            )
        }
    }
    HorizontalDivider(
        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f),
        thickness = 0.5.dp,
    )
}

@Composable
internal fun ComposeField(
    value: String,
    onChange: (String) -> Unit,
    label: String,
    field: String = "",
    suggestions: List<ContactSuggestion> = emptyList(),
    onFocus: (field: String, value: String) -> Unit = { _, _ -> },
    onAcceptSuggestion: (field: String, contact: ContactSuggestion) -> Unit = { _, _ -> },
    modifier: Modifier = Modifier,
    placeholder: String = "",
    autoFocus: Boolean = false,
    trailingContent: @Composable (RowScope.() -> Unit)? = null,
    labelWidth: Dp = 0.dp,
    /** Whether it holds people, each shown as a chip. */
    recipients: Boolean = field in RECIPIENT_FIELDS,
) {
    var isFocused by remember { mutableStateOf(false) }
    val isRecipientField = recipients
    val focusRequester = remember { FocusRequester() }
    val drag = LocalRecipientDrag.current.takeIf { isRecipientField }
    // Where a dragged chip can land: a field gone (Cc and Bcc folding away)
    // is no longer one.
    if (drag != null) {
        DisposableEffect(drag, field) { onDispose { drag.fieldBounds.remove(field) } }
    }
    val dropHere = drag != null && drag.target == field

    Column(
        modifier.then(
            if (drag == null) Modifier else Modifier.onGloballyPositioned { drag.fieldBounds[field] = it.boundsInRoot() },
        ),
    ) {
        Row(
            modifier =
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .then(if (dropHere) Modifier.background(MaterialTheme.colorScheme.primary.copy(alpha = 0.1f)) else Modifier)
                    // A tap anywhere on the row, its label included, lands in the field.
                    .pointerInput(Unit) { detectTapGestures { focusRequester.requestFocus() } }
                    .padding(start = 16.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = if (labelWidth > 0.dp) Modifier.width(labelWidth) else Modifier,
            )

            Box(modifier = Modifier.weight(1f)) {
                if (isRecipientField) {
                    RecipientChipsInput(
                        value = value,
                        onChange = onChange,
                        field = field,
                        placeholder = placeholder,
                        keyboardOptions = nativeTextKeyboardOptions,
                        onFocusChanged = {
                            isFocused = it.isFocused
                            if (it.isFocused && field.isNotBlank()) onFocus(field, value)
                        },
                        isFocused = isFocused,
                        focusRequester = focusRequester,
                    )
                } else {
                    BasicTextField(
                        value = value,
                        onValueChange = onChange,
                        keyboardOptions = nativeTextKeyboardOptions,
                        textStyle = MaterialTheme.typography.bodyMedium.copy(color = MaterialTheme.colorScheme.onSurface),
                        cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .focusRequester(focusRequester)
                                .onFocusChanged {
                                    isFocused = it.isFocused
                                    if (it.isFocused && field.isNotBlank()) onFocus(field, value)
                                },
                        decorationBox = { innerTextField ->
                            Box(
                                modifier = Modifier.padding(vertical = 12.dp),
                                contentAlignment = Alignment.CenterStart,
                            ) {
                                if (value.isEmpty() && placeholder.isNotEmpty()) {
                                    Text(
                                        text = placeholder,
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
                                    )
                                }
                                innerTextField()
                            }
                        },
                    )
                }
            }

            if (trailingContent != null) {
                trailingContent()
            }
        }

        HorizontalDivider(
            color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f),
            thickness = 0.5.dp,
        )

        val activeInputText = if (isRecipientField) parseRecipients(value).second else value
        val showSuggestions = isFocused && suggestions.isNotEmpty() && activeInputText.trim().isNotEmpty()

        if (showSuggestions) {
            Surface(
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                ) {
                    suggestions.forEach { contact ->
                        Row(
                            modifier =
                                Modifier
                                    .fillMaxWidth()
                                    .clickable { onAcceptSuggestion(field, contact) }
                                    .padding(horizontal = 24.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(16.dp),
                        ) {
                            Box(
                                modifier =
                                    Modifier
                                        .size(36.dp)
                                        .background(getAvatarColor(contact.addr), CircleShape),
                                contentAlignment = Alignment.Center,
                            ) {
                                val initials = if (contact.name.isNotEmpty()) contact.name.take(1).uppercase() else contact.addr.take(1).uppercase()
                                Text(
                                    text = initials,
                                    color = Color.White,
                                    fontWeight = FontWeight.Bold,
                                    fontSize = 14.sp,
                                )
                            }
                            Column {
                                if (contact.name.isNotEmpty()) {
                                    Text(
                                        text = contact.name,
                                        style = MaterialTheme.typography.bodyMedium,
                                        fontWeight = FontWeight.Bold,
                                        color = MaterialTheme.colorScheme.onSurface,
                                    )
                                }
                                Text(
                                    text = contact.addr,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                }
            }
            HorizontalDivider(
                color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f),
                thickness = 0.5.dp,
            )
        }
    }
}

// The quote of the message being answered, folded away under the body: a tap on
// the dots unfolds it into the body, a long press offers to drop it instead.
@Composable
private fun FoldedQuoteChip(
    onExpand: () -> Unit,
    onRemove: () -> Unit,
) {
    var menuOpen by remember { mutableStateOf(false) }
    Box(Modifier.padding(horizontal = 16.dp)) {
        QuoteToggle(
            open = false,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            onToggle = onExpand,
            onLongClick = { menuOpen = true },
        )
        MeronDropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
            DropdownMenuItem(
                text = { Text(tr("chat.showQuotedText")) },
                onClick = {
                    menuOpen = false
                    onExpand()
                },
            )
            DropdownMenuItem(
                text = { Text(tr("composer.removeQuotedText"), color = MaterialTheme.colorScheme.error) },
                leadingIcon = { Icon(Icons.Filled.Delete, contentDescription = null, tint = MaterialTheme.colorScheme.error) },
                onClick = {
                    menuOpen = false
                    onRemove()
                },
            )
        }
    }
}
