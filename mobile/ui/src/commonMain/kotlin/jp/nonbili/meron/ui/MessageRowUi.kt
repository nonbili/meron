package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Forward
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.formatRecipientSummary

private const val COLLAPSED_PREVIEW_CHARS = 200

/**
 * One message in the traditional conversation layout: a full-width card that
 * collapses to a two-line summary, the way classic mail clients stack a thread.
 * The chat layout's [MessageBubble] is the alternative (see
 * [ConversationLayout]); both share [MessageBodyContent] for the body, so the
 * two differ only in chrome.
 */
@Composable
internal fun MessageRow(
    message: MessageBody,
    outgoing: Boolean,
    preferHtml: Boolean,
    searchQuery: String,
    activeSearchMatch: Boolean,
    expanded: Boolean,
    onToggleExpanded: () -> Unit,
    actionsEnabled: Boolean,
    itemActionsEnabled: Boolean,
    showSubject: Boolean,
    isRss: Boolean,
    remoteContent: MessageRemoteContent,
    onForward: (MessageBody) -> Unit,
    onReplyAllToMessage: (MessageBody) -> Unit,
    canReplyAllToMessage: (MessageBody) -> Boolean,
    onEditAsNew: (MessageBody) -> Unit,
    onOpenDraft: (MessageBody) -> Unit,
    onToggleRead: (MessageBody) -> Unit,
    onToggleStarred: (MessageBody) -> Unit,
    onDelete: (MessageBody) -> Unit,
    onOpenAttachment: (MessageAttachment) -> Unit,
    onSaveAttachment: (MessageAttachment) -> Unit,
    loadImageAttachment: suspend (MessageAttachment) -> ImageBitmap?,
    onOpenImageAttachment: (MessageAttachment) -> Unit,
    onOpenHtmlImage: (String) -> Unit,
    onCopyMessageText: (String, String) -> Unit,
    onComposeTo: (String) -> Unit,
    onOpenUrl: (String) -> Unit,
    onRetryLoad: () -> Unit,
    onRespondToInvite: (MessageBody, String) -> Unit = { _, _ -> },
    onRemoveInviteEvent: (MessageBody) -> Unit = {},
    onAddInviteToCalendar: (MessageBody) -> Unit = {},
) {
    val shape = RoundedCornerShape(12.dp)
    val textColor = MaterialTheme.colorScheme.onSurface
    val mutedColor = textColor.copy(alpha = 0.6f)
    val isDraft = folderIsDrafts(message.folderId)
    val senderLabel = messageSenderLabel(message, outgoing)
    Surface(
        color = MaterialTheme.colorScheme.surface,
        shape = shape,
        modifier =
            Modifier
                .fillMaxWidth()
                .clip(shape)
                .then(
                    if (activeSearchMatch) {
                        Modifier.border(2.dp, Color(0xFFFFC107), shape)
                    } else {
                        Modifier
                    },
                ),
    ) {
        if (!expanded) {
            CollapsedMessageRow(
                message = message,
                senderLabel = senderLabel,
                isDraft = isDraft,
                textColor = textColor,
                mutedColor = mutedColor,
                remoteContent = remoteContent,
                preferHtml = preferHtml,
                searchQuery = searchQuery,
                isRss = isRss,
                onClick = onToggleExpanded,
            )
        } else {
            Column(
                Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                MessageRowHeader(
                    message = message,
                    senderLabel = senderLabel,
                    outgoing = outgoing,
                    isDraft = isDraft,
                    isRss = isRss,
                    textColor = textColor,
                    mutedColor = mutedColor,
                    remoteContent = remoteContent,
                    preferHtml = preferHtml,
                    searchQuery = searchQuery,
                    actionsEnabled = actionsEnabled,
                    itemActionsEnabled = itemActionsEnabled,
                    onToggleExpanded = onToggleExpanded,
                    onForward = onForward,
                    onReplyAllToMessage = onReplyAllToMessage,
                    canReplyAllToMessage = canReplyAllToMessage,
                    onEditAsNew = onEditAsNew,
                    onOpenDraft = onOpenDraft,
                    onToggleRead = onToggleRead,
                    onToggleStarred = onToggleStarred,
                    onDelete = onDelete,
                    onCopyMessageText = onCopyMessageText,
                    onOpenUrl = onOpenUrl,
                    onComposeTo = onComposeTo,
                )
                ProvideQuoteSelection(message, isRss) {
                    MessageBodyContent(
                        message = message,
                        isRss = isRss,
                        textColor = textColor,
                        preferHtml = preferHtml,
                        searchQuery = searchQuery,
                        activeSearchMatch = activeSearchMatch,
                        showSubject = showSubject,
                        // Uncapped: a full-width reading view shows the whole
                        // message and the conversation list does the scrolling.
                        bodyMaxHeight = Dp.Unspecified,
                        surface = MaterialTheme.colorScheme.surface,
                        remoteContent = remoteContent,
                        onOpenAttachment = onOpenAttachment,
                        onSaveAttachment = onSaveAttachment,
                        loadImageAttachment = loadImageAttachment,
                        onOpenImageAttachment = onOpenImageAttachment,
                        onOpenHtmlImage = onOpenHtmlImage,
                        onOpenUrl = onOpenUrl,
                        onRetryLoad = onRetryLoad,
                        onRespondToInvite = { response -> onRespondToInvite(message, response) },
                        onRemoveInviteEvent = { onRemoveInviteEvent(message) },
                        onAddInviteToCalendar = { onAddInviteToCalendar(message) },
                    )
                }
            }
        }
    }
}

@Composable
private fun CollapsedMessageRow(
    message: MessageBody,
    senderLabel: String,
    isDraft: Boolean,
    textColor: Color,
    mutedColor: Color,
    // A collapsed row shows the blocked-content marker too: it is what tells the
    // reader the message is holding something back before they open it.
    remoteContent: MessageRemoteContent,
    preferHtml: Boolean,
    searchQuery: String,
    isRss: Boolean,
    onClick: () -> Unit,
) {
    val translatedBody =
        LocalMessageTranslations.current
            .takeIf { searchQuery.isBlank() }
            ?.state(message)
            ?.translatedBody
    val preview =
        remember(message.id, message.body, message.bodyHtml, translatedBody) {
            (translatedBody ?: messagePlainText(message))
                .replace(Regex("\\s+"), " ")
                .trim()
                .take(COLLAPSED_PREVIEW_CHARS)
        }
    Column(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Row(
            Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                senderLabel,
                modifier = Modifier.weight(1f),
                fontSize = 13.sp,
                fontWeight = if (message.unread) FontWeight.Bold else FontWeight.SemiBold,
                color = textColor,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            RemoteContentButton(
                message = message,
                remoteContent = remoteContent,
                preferHtml = preferHtml && translatedBody == null,
                searchQuery = searchQuery,
            )
            MessageRowBadges(message = message, isDraft = isDraft, mutedColor = mutedColor)
        }
        // Every item in a feed thread comes from the same feed, so the title is
        // what tells the collapsed rows apart.
        val title = message.subject.takeIf { isRss && it.isNotBlank() }
        Text(
            title ?: preview,
            fontSize = 12.5.sp,
            color = if (title != null) textColor else mutedColor,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** Beside the time of a message the user forwarded, here or in another client. */
@Composable
internal fun ForwardedMark(tint: Color) {
    Icon(
        Icons.AutoMirrored.Filled.Forward,
        contentDescription = tr("chat.forwarded"),
        modifier = Modifier.size(13.dp),
        tint = tint,
    )
}

/** Draft/attachment/star/forwarded markers and the timestamp, shared by both states of a row. */
@Composable
private fun MessageRowBadges(
    message: MessageBody,
    isDraft: Boolean,
    mutedColor: Color,
) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (isDraft) {
            Text(
                text = tr("chat.draft"),
                color = MaterialTheme.colorScheme.onErrorContainer,
                fontSize = 10.sp,
                fontWeight = FontWeight.Bold,
                modifier =
                    Modifier
                        .clip(RoundedCornerShape(4.dp))
                        .background(MaterialTheme.colorScheme.errorContainer)
                        .padding(horizontal = 4.dp, vertical = 1.dp),
            )
        }
        if (message.hasAttachments) {
            Icon(
                Icons.Filled.AttachFile,
                contentDescription = null,
                modifier = Modifier.size(13.dp),
                tint = mutedColor,
            )
        }
        if (message.starred) {
            Icon(
                Icons.Filled.Star,
                contentDescription = null,
                modifier = Modifier.size(13.dp),
                tint = Color(0xFFF59E0B),
            )
        }
        if (message.forwarded) ForwardedMark(tint = mutedColor)
        Text(
            formatInboxTimestamp(message.dateEpochSeconds),
            fontSize = 10.5.sp,
            color = mutedColor,
        )
    }
}

/**
 * The header of an expanded [MessageRow]: sender, badges and the row's actions.
 * The conversation pins a copy of this over the list while a long message
 * scrolls past (see [pinnedHeaderMessageIndex]), so it lives on its own and
 * keeps no state the card below needs to share.
 */
@Composable
internal fun MessageRowHeader(
    message: MessageBody,
    senderLabel: String,
    outgoing: Boolean,
    isDraft: Boolean,
    isRss: Boolean,
    textColor: Color,
    mutedColor: Color,
    // Whether this message's remote content may load, for the header's reveal
    // affordance (see [RemoteContentButton]).
    remoteContent: MessageRemoteContent,
    preferHtml: Boolean,
    searchQuery: String,
    actionsEnabled: Boolean,
    itemActionsEnabled: Boolean,
    onToggleExpanded: () -> Unit,
    onForward: (MessageBody) -> Unit,
    onReplyAllToMessage: (MessageBody) -> Unit,
    canReplyAllToMessage: (MessageBody) -> Boolean,
    onEditAsNew: (MessageBody) -> Unit,
    onOpenDraft: (MessageBody) -> Unit,
    onToggleRead: (MessageBody) -> Unit,
    onToggleStarred: (MessageBody) -> Unit,
    onDelete: (MessageBody) -> Unit,
    onCopyMessageText: (String, String) -> Unit,
    onOpenUrl: (String) -> Unit,
    onComposeTo: (String) -> Unit,
    // One row: the sender and the actions, without the recipients line or the
    // address details it opens. For the copy pinned over a long message, which
    // sits on top of the text being read.
    compact: Boolean = false,
) {
    val translations = LocalMessageTranslations.current.takeIf { searchQuery.isBlank() }
    var addressesOpen by remember(message.id) { mutableStateOf(false) }
    Row(
        Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        // Tapping the header collapses the message again; the
        // chevron beside the sender opens the full addresses, as it
        // does on a chat bubble.
        Column(
            Modifier
                .weight(1f)
                .clip(RoundedCornerShape(4.dp))
                .clickable(onClick = onToggleExpanded)
                .padding(vertical = 2.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    senderLabel,
                    modifier = Modifier.weight(1f, fill = false),
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Bold,
                    color = textColor,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                // An outgoing message already names its recipients here,
                // so the details toggle rides beside them.
                if (outgoing && !isRss && !compact) {
                    AddressDetailsChevron(addressesOpen, mutedColor) { addressesOpen = !addressesOpen }
                }
            }
            // Who received it, Gmail-style: the others by name when a reply-all
            // would reach someone the plain reply misses — otherwise the reader
            // answers the sender alone without noticing them — and "me" when
            // it's only us. The chevron here opens the full addresses. A feed
            // item has no recipients, so it gets neither.
            if (!outgoing && !isRss && !compact) {
                val me = tr("threads.me")
                val recipients =
                    remember(message.to, message.cc) { formatRecipientSummary(message.to, message.cc) }
                        .takeIf { canReplyAllToMessage(message) }
                        .orEmpty()
                        .ifBlank { me }
                Row(
                    Modifier
                        .clip(RoundedCornerShape(4.dp))
                        .clickable { addressesOpen = !addressesOpen },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(
                        tr("chat.toRecipients", mapOf("recipients" to recipients)),
                        modifier = Modifier.weight(1f, fill = false),
                        fontSize = 11.sp,
                        color = mutedColor,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    AddressDetailsChevron(addressesOpen, mutedColor) { addressesOpen = !addressesOpen }
                }
            }
        }
        RemoteContentButton(
            message = message,
            remoteContent = remoteContent,
            preferHtml = preferHtml && translations?.state(message)?.translatedBody == null,
            searchQuery = searchQuery,
        )
        MessageRowBadges(message = message, isDraft = isDraft, mutedColor = mutedColor)
        // The conversation already shows the message at full width, so only
        // a draft gets a button: it opens the draft in the composer.
        if (isDraft) {
            IconButton(
                onClick = { onOpenDraft(message) },
                modifier = Modifier.size(24.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.Edit,
                    contentDescription = tr("chat.draft"),
                    modifier = Modifier.size(15.dp),
                    tint = mutedColor,
                )
            }
        }
        MessageActionsButton(
            preferHtml = preferHtml,
            allowRemote = remoteContent.allowRemote,
            message = message,
            translations = translations,
            isRss = isRss,
            tint = mutedColor,
            actionsEnabled = actionsEnabled,
            itemActionsEnabled = itemActionsEnabled,
            onForward = onForward,
            onReplyAllToMessage = onReplyAllToMessage,
            canReplyAllToMessage = canReplyAllToMessage,
            onEditAsNew = onEditAsNew,
            onToggleRead = onToggleRead,
            onToggleStarred = onToggleStarred,
            onDelete = onDelete,
            onCopyMessageText = onCopyMessageText,
            onOpenUrl = onOpenUrl,
        )
    }
    if (addressesOpen) {
        MessageAddressDetails(
            message = message,
            onCopy = onCopyMessageText,
            onComposeTo = onComposeTo,
            textColor = textColor,
            modifier = Modifier.padding(bottom = 2.dp),
        )
    }
}

@Composable
private fun AddressDetailsChevron(
    open: Boolean,
    tint: Color,
    onToggle: () -> Unit,
) {
    Icon(
        if (open) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore,
        contentDescription = if (open) tr("chat.hideDetails") else tr("chat.showDetails"),
        modifier =
            Modifier
                .clip(RoundedCornerShape(4.dp))
                .clickable(onClick = onToggle)
                .size(16.dp),
        tint = tint,
    )
}

/** "To: …" for a message the account sent, the sender's name otherwise. */
@Composable
internal fun messageSenderLabel(
    message: MessageBody,
    outgoing: Boolean,
): String =
    if (outgoing) {
        val recipients = remember(message.to, message.cc) { formatRecipientSummary(message.to, message.cc) }
        if (recipients.isBlank()) {
            message.from.ifBlank { message.fromAddr }
        } else {
            tr("chat.toRecipients", mapOf("recipients" to recipients))
        }
    } else {
        message.from.ifBlank { message.fromAddr }
    }
