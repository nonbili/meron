package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.DragHandle
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.FilterList
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.Rule
import jp.nonbili.meron.shared.RuleCondition
import jp.nonbili.meron.shared.RuleMatches
import jp.nonbili.meron.shared.RuleStatus
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.ruleAddresses
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import sh.calvin.reorderable.ReorderableColumn

private val NEW_RULE = Rule()

/** A condition as the editor holds it: [key] keeps a row's fields its own while others come and go. */
private data class ConditionRow(
    val key: Int,
    val condition: RuleCondition,
)

private var nextConditionKey = 0

private fun conditionRow(condition: RuleCondition = RuleCondition()) = ConditionRow(nextConditionKey++, condition)

/** The fields a new row may take: `words` only ever comes from an older rule. */
private val RULE_FIELDS =
    listOf(
        "from",
        "to",
        "participant",
        "subject",
        "body",
        "subject_or_body",
        "attachment_name",
        "folder",
        "tag",
        "attachment",
        "unread",
        "starred",
    )

/**
 * Whether a condition says anything: one left blank is dropped on save. A pattern, a folder or an
 * attachment name stays, for the core to refuse: dropping a rule's only one would make it take all
 * mail.
 */
private fun RuleCondition.isSet(): Boolean = !valued || value.isNotBlank() || regex || field == "folder" || field == "attachment_name"

private const val RUN_POLL_MS = 1500L
private const val ACTIVITY_SHOWN = 20

// "now" is arrival with no delay, kept apart so that choosing "After it
// arrives" doesn't fall back to it while the amount is still empty.
private val TIMINGS = listOf("now", "arrival", "read", "age")
private val UNITS = listOf("minutes", "hours", "days")
private val UNIT_SECONDS = mapOf("minutes" to 60L, "hours" to 3600L, "days" to 86400L)
private const val MAX_DELAY_SECONDS = 315_360_000L

/** The largest unit that holds the delay whole, so 30 days isn't shown as 43200 minutes. */
private fun splitDelay(seconds: Long): Pair<String, String> {
    val unit = listOf("days", "hours").firstOrNull { seconds > 0 && seconds % UNIT_SECONDS.getValue(it) == 0L } ?: "minutes"
    return (seconds.toDouble() / UNIT_SECONDS.getValue(unit)).toString().removeSuffix(".0") to unit
}

/** The delay in seconds, or null while the amount isn't a usable one. */
private fun delaySeconds(
    timing: String,
    amount: String,
    unit: String,
): Long? {
    if (timing == "now") return 0
    val value = amount.trim().toDoubleOrNull()?.takeIf { it.isFinite() && it >= 0 } ?: return null
    return kotlin.math
        .round(value * UNIT_SECONDS.getValue(unit))
        .toLong()
        .takeIf { it <= MAX_DELAY_SECONDS }
}

/** What the settings bar shows while a rule is open: its title, and how back closes it. */
internal class RuleEditorBar(
    val title: String,
    val close: () -> Unit,
)

@Composable
private fun DiscardRuleQuestion(
    onDismiss: () -> Unit,
    onDiscard: () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("contacts.notesDiscard")) },
        confirmButton = { TextButton(onClick = onDiscard) { Text(tr("buttons.discard")) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("mobile.compose.keepEditing")) } },
    )
}

internal enum class ConnectedPosition {
    Single,
    First,
    Middle,
    Last,
}

internal fun connectedShape(
    position: ConnectedPosition,
    corner: Dp = 16.dp,
    innerCorner: Dp = 4.dp,
): RoundedCornerShape =
    when (position) {
        ConnectedPosition.Single -> RoundedCornerShape(corner)
        ConnectedPosition.First -> RoundedCornerShape(topStart = corner, topEnd = corner, bottomStart = innerCorner, bottomEnd = innerCorner)
        ConnectedPosition.Middle -> RoundedCornerShape(innerCorner)
        ConnectedPosition.Last -> RoundedCornerShape(topStart = innerCorner, topEnd = innerCorner, bottomStart = corner, bottomEnd = corner)
    }

internal val CONNECTED_GAP = 2.dp

private fun accountLabel(account: AccountSummary): String = account.displayName.ifEmpty { account.email }

/** How a rule's target reads: its account too when there is more than one. */
internal fun MeronMobileState.targetLabel(
    accounts: List<AccountSummary>,
    accountId: String,
    folder: String,
): String {
    val name = foldersByAccount[accountId]?.firstOrNull { it.name == folder }?.displayName ?: folder
    val account = accounts.firstOrNull { it.id == accountId }
    return if (accounts.size > 1 && account != null) "${accountLabel(account)} / $name" else name
}

@Composable
internal fun MeronMobileState.moveLabel(
    accounts: List<AccountSummary>,
    rule: Rule,
): String =
    when (rule.moveTo) {
        "archive" -> tr("folders.roles.archive")
        "trash" -> tr("folders.roles.trash")
        "folder" -> if (rule.folderAccount.isEmpty()) rule.folder else targetLabel(accounts, rule.folderAccount, rule.folder)
        else -> tr("rules.chooseFolder")
    }

@Composable
private fun MeronMobileState.ruleSummary(
    accounts: List<AccountSummary>,
    rule: Rule,
): String =
    listOfNotNull(
        tr("rules.sentMail").takeIf { rule.sent },
        if (rule.trigger == "arrival" && rule.delaySeconds == 0L) {
            null
        } else {
            val (amount, unit) = splitDelay(rule.delaySeconds)
            tr("rules.summary.${rule.trigger}", mapOf("duration" to tr("rules.duration.$unit", mapOf("count" to amount))))
        },
        tr("rules.summaryTags", mapOf("tags" to rule.tags.joinToString(", "))).takeIf { rule.tags.isNotEmpty() },
        tr("notification.actionMarkRead").takeIf { rule.markRead },
        tr("chat.star").takeIf { rule.star },
        tr("rules.summaryCopy", mapOf("folder" to targetLabel(accounts, rule.copyAccount, rule.copyFolder)))
            .takeIf { rule.copyFolder.isNotEmpty() },
        tr("rules.summaryForward", mapOf("addresses" to rule.forwardTo)).takeIf { rule.forwardTo.isNotEmpty() },
        tr("rules.summaryMove", mapOf("folder" to moveLabel(accounts, rule))).takeIf { rule.moveTo.isNotEmpty() },
    ).joinToString(" · ")

/** A rule's target: `options` first, then every folder of every account. */
@Composable
internal fun MeronMobileState.RuleTargetRow(
    title: String,
    value: String,
    accounts: List<AccountSummary>,
    options: List<Pair<String, () -> Unit>>,
    // Opens the list as soon as it shows, for a target just asked for.
    autoOpen: Boolean = false,
    onPick: (accountId: String, folder: String) -> Unit,
) {
    var open by remember { mutableStateOf(autoOpen) }
    // With several accounts, the one whose folders are showing.
    var opened by remember { mutableStateOf<AccountSummary?>(null) }

    fun close() {
        open = false
        opened = null
    }
    val folderAccount = opened ?: accounts.singleOrNull()
    Box(Modifier.fillMaxWidth()) {
        Row(
            modifier =
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .clickable { open = true }
                    .padding(vertical = 6.dp, horizontal = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                title,
                style = MaterialTheme.typography.bodyLarge,
                modifier = Modifier.weight(1f),
            )
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    value,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Icon(
                    Icons.Filled.ArrowDropDown,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        MeronDropdownMenu(expanded = open, onDismissRequest = ::close) {
            if (opened != null) {
                DropdownMenuItem(text = { Text(tr("buttons.back")) }, onClick = { opened = null })
            } else {
                options.forEach { (label, pick) ->
                    DropdownMenuItem(
                        text = { Text(label) },
                        onClick = {
                            close()
                            pick()
                        },
                    )
                }
            }
            if (folderAccount != null) {
                foldersByAccount[folderAccount.id].orEmpty().forEach { folder ->
                    DropdownMenuItem(
                        text = { Text(folder.displayName) },
                        onClick = {
                            close()
                            onPick(folderAccount.id, folder.name)
                        },
                    )
                }
            } else {
                accounts.forEach { account ->
                    DropdownMenuItem(
                        text = { Text(accountLabel(account)) },
                        leadingIcon = {
                            AccountBadgeAvatar(
                                label = accountLabel(account),
                                avatarUrl = account.avatarUrl,
                                size = 20.dp,
                                fallbackIcon = accountAvatarFallbackIcon(account),
                            )
                        },
                        onClick = { opened = account },
                    )
                }
            }
        }
    }
}

@Composable
private fun ruleFieldLabel(field: String): String =
    when (field) {
        "from" -> tr("composer.fields.from")
        "to" -> tr("composer.fields.to")
        "participant" -> tr("rules.field.participant")
        "subject" -> tr("composer.fields.subject")
        "body" -> tr("rules.field.body")
        "subject_or_body" -> tr("rules.field.subjectOrBody")
        "attachment_name" -> tr("rules.field.attachmentName")
        "folder" -> tr("rules.field.folder")
        "words" -> tr("rules.field.words")
        "tag" -> tr("rules.field.tag")
        "attachment" -> tr("filters.hasAttachment")
        "unread" -> tr("filters.unread")
        "starred" -> tr("filters.starred")
        else -> field
    }

/** One way a condition can compare: what it says, whether it negates, and whether it takes a pattern. */
private data class RuleOperator(
    val label: String,
    val negate: Boolean,
    val regex: Boolean = false,
)

/** What a condition's choices say: it holds, or it doesn't, and for text, as a pattern too. */
@Composable
private fun ruleOperators(condition: RuleCondition): List<RuleOperator> =
    when {
        !condition.valued -> {
            listOf(RuleOperator(tr("rules.op.yes"), false), RuleOperator(tr("rules.op.no"), true))
        }

        condition.field == "tag" || condition.field == "folder" -> {
            listOf(RuleOperator(tr("rules.op.is"), false), RuleOperator(tr("rules.op.isNot"), true))
        }

        else -> {
            listOf(RuleOperator(tr("rules.op.contains"), false), RuleOperator(tr("rules.op.notContains"), true)) +
                if (condition.readsText) {
                    listOf(
                        RuleOperator(tr("rules.op.matches"), false, regex = true),
                        RuleOperator(tr("rules.op.notMatches"), true, regex = true),
                    )
                } else {
                    emptyList()
                }
        }
    }

/** A rule's conditions in the editor's own words. */
@Composable
private fun ruleConditionSummary(rule: Rule): String {
    val parts =
        rule.conditions.filter { it.isSet() }.map { condition ->
            val label = ruleFieldLabel(condition.field)
            val value = if (condition.regex) "/${condition.value}/" else condition.value.trim()
            // How it reads the text matters as much as what it looks for.
            val options =
                listOfNotNull(
                    tr("rules.ignoreAccents").takeIf { condition.ignoreAccents },
                    tr("rules.skipQuoted").takeIf { condition.skipQuoted },
                )
            val text =
                (if (condition.valued) "$label: $value" else label) +
                    if (options.isEmpty()) "" else " (${options.joinToString(", ")})"
            if (condition.negate) tr("rules.summary.not", mapOf("condition" to text)) else text
        }
    if (parts.isEmpty()) return tr("rules.allMail")
    val joined = parts.joinToString(" · ")
    return if (rule.matchAny && parts.size > 1) tr("rules.summaryAny", mapOf("conditions" to joined)) else joined
}

/** A compact choice inside a condition's row. */
@Composable
private fun ConditionPicker(
    value: String,
    description: String,
    options: List<Pair<String, () -> Unit>>,
    modifier: Modifier = Modifier,
) {
    var open by remember { mutableStateOf(false) }
    Box(modifier) {
        Row(
            modifier =
                Modifier
                    .clip(RoundedCornerShape(8.dp))
                    .clickable { open = true }
                    .semantics { contentDescription = "$description: $value" }
                    .padding(vertical = 6.dp, horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                value,
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            Icon(
                Icons.Filled.ArrowDropDown,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        MeronDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            options.forEach { (label, pick) ->
                DropdownMenuItem(
                    text = { Text(label) },
                    onClick = {
                        open = false
                        pick()
                    },
                )
            }
        }
    }
}

/** A switch on how a condition reads its text, under the condition's value. */
@Composable
private fun RuleConditionOption(
    label: String,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
) {
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(8.dp))
                .toggleable(value = checked, role = Role.Checkbox, onValueChange = onChange)
                .padding(end = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked = checked, onCheckedChange = null)
        Spacer(Modifier.width(8.dp))
        Text(label, style = MaterialTheme.typography.bodyMedium)
    }
}

/**
 * One card per condition: what to look at, whether it should or shouldn't match, and the value,
 * which depends on the field. With several, whether all or any one of them has to hold.
 */
@Composable
private fun MeronMobileState.RuleConditionsEditor(
    rows: List<ConditionRow>,
    matchAny: Boolean,
    // For mail the user sends, acted on before any body is downloaded.
    sent: Boolean,
    onChange: (List<ConditionRow>, Boolean) -> Unit,
) {
    fun update(
        key: Int,
        next: RuleCondition,
    ) = onChange(rows.map { if (it.key == key) it.copy(condition = next) else it }, matchAny)

    var tags by remember { mutableStateOf(emptyList<String>()) }
    val wantsTags = rows.any { it.condition.field == "tag" }
    LaunchedEffect(wantsTags) {
        if (wantsTags) tags = loadTagCounts().map { it.tag }.sorted()
    }
    val count = rows.size + 1 + if (rows.size > 1) 1 else 0
    var at = 0

    fun position(): ConnectedPosition {
        val index = at++
        return when {
            count == 1 -> ConnectedPosition.Single
            index == 0 -> ConnectedPosition.First
            index == count - 1 -> ConnectedPosition.Last
            else -> ConnectedPosition.Middle
        }
    }
    if (rows.size > 1) {
        val all = tr("rules.match.all")
        val any = tr("rules.match.any")
        Surface(
            shape = connectedShape(position()),
            color = MaterialTheme.colorScheme.surface,
            tonalElevation = 1.dp,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(tr("rules.match"), style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                ConditionPicker(
                    value = if (matchAny) any else all,
                    description = tr("rules.match"),
                    options = listOf(all to { onChange(rows, false) }, any to { onChange(rows, true) }),
                )
            }
        }
        Spacer(Modifier.height(CONNECTED_GAP))
    }
    rows.forEach { row ->
        key(row.key) {
            val condition = row.condition
            val label = ruleFieldLabel(condition.field)
            val operators = ruleOperators(condition)
            val operator =
                operators.firstOrNull { it.negate == condition.negate && it.regex == condition.regex } ?: operators.first()
            val fieldOptions =
                // A row keeps the field it has, even one no new row is offered. Sent mail is
                // always in Sent, and acted on before its body is here.
                (
                    RULE_FIELDS.filterNot { sent && (RuleCondition(field = it).readsBody || it == "folder") } +
                        listOf(condition.field)
                ).distinct()
                    .map { field ->
                        ruleFieldLabel(field) to {
                            // A value only carries over between fields that take the same kind:
                            // text can't become a tag, which has to be one there is.
                            fun kind(of: String) =
                                when {
                                    !RuleCondition(field = of).valued -> ""
                                    RuleCondition(field = of).readsAddresses -> "address"
                                    of == "tag" || of == "folder" -> of
                                    else -> "text"
                                }
                            val next = RuleCondition(field = field)
                            // A pattern stays one between text fields; options go where they mean nothing.
                            val kept =
                                (kind(field).isNotEmpty() && kind(field) == kind(condition.field)) ||
                                    (next.readsText && condition.readsText)
                            update(
                                row.key,
                                condition.copy(
                                    field = field,
                                    value = if (kept) condition.value else "",
                                    regex = next.readsText && condition.regex,
                                    ignoreAccents = next.readsText && condition.ignoreAccents,
                                    skipQuoted = next.readsBody && condition.skipQuoted,
                                ),
                            )
                        }
                    }
            Surface(
                shape = connectedShape(position()),
                color = MaterialTheme.colorScheme.surface,
                tonalElevation = 1.dp,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        ConditionPicker(
                            value = label,
                            description = tr("rules.field"),
                            options = fieldOptions,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        Spacer(Modifier.width(4.dp))
                        ConditionPicker(
                            value = operator.label,
                            description = tr("rules.op"),
                            options =
                                operators.map { option ->
                                    option.label to {
                                        update(row.key, condition.copy(negate = option.negate, regex = option.regex))
                                    }
                                },
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        Spacer(Modifier.weight(1f))
                        IconButton(onClick = { onChange(rows.filter { it.key != row.key }, matchAny) }) {
                            Icon(
                                Icons.Filled.Close,
                                contentDescription = tr("rules.removeCondition"),
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                    if (condition.valued) {
                        Box(Modifier.padding(end = 12.dp)) {
                            if (condition.field == "tag") {
                                // Picked from the tags there are: one mistyped would match
                                // nothing, or everything when negated.
                                val shown = if (condition.value.isEmpty() || condition.value in tags) tags else listOf(condition.value) + tags
                                ConditionPicker(
                                    value = condition.value.ifEmpty { tr("rules.chooseTag") },
                                    description = label,
                                    options = shown.map { tag -> tag to { update(row.key, condition.copy(value = tag)) } },
                                )
                            } else if (condition.readsAddresses && !condition.regex) {
                                SearchOptionsAddressField(this@RuleConditionsEditor, "", label, condition.value, {}) {
                                    update(row.key, condition.copy(value = ruleAddresses(it)))
                                }
                            } else {
                                SearchOptionsTextField(label, condition.value, {}) { update(row.key, condition.copy(value = it)) }
                            }
                        }
                    }
                    if (condition.readsText) {
                        RuleConditionOption(tr("rules.ignoreAccents"), condition.ignoreAccents) {
                            update(row.key, condition.copy(ignoreAccents = it))
                        }
                    }
                    if (condition.readsBody) {
                        RuleConditionOption(tr("rules.skipQuoted"), condition.skipQuoted) {
                            update(row.key, condition.copy(skipQuoted = it))
                        }
                    }
                }
            }
            Spacer(Modifier.height(CONNECTED_GAP))
        }
    }
    Surface(
        onClick = { onChange(rows + conditionRow(), matchAny) },
        shape = connectedShape(position()),
        color = MaterialTheme.colorScheme.surface,
        tonalElevation = 1.dp,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                Icons.Filled.Add,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(20.dp),
            )
            Spacer(Modifier.width(16.dp))
            Text(
                tr("rules.addCondition"),
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
    }
}

@Composable
private fun MeronMobileState.RuleImportDialog(
    onRulesChanged: (List<Rule>) -> Unit,
    onDismiss: () -> Unit,
) {
    var source by remember { mutableStateOf("") }
    var preview by remember { mutableStateOf<Rule?>(null) }
    var working by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val coroutines = rememberCoroutineScope()
    val rule = preview
    val conflict = tr("rules.changedElsewhere")
    val invalid = tr("rules.importInvalid")
    val saveFailed = tr("rules.importSaveFailed")
    MeronAlertDialog(
        onDismissRequest = { if (!working) onDismiss() },
        title = { Text(tr("rules.import")) },
        text = {
            Column(
                modifier = Modifier.heightIn(max = 280.dp).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (rule == null) {
                    OutlinedTextField(
                        value = source,
                        onValueChange = {
                            source = it
                            error = null
                        },
                        placeholder = { Text(tr("rules.importPlaceholder")) },
                        textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        isError = error != null,
                        enabled = !working,
                        maxLines = 5,
                        modifier = Modifier.fillMaxWidth(),
                    )
                } else {
                    if (rule.name.isNotEmpty()) Text(rule.name, style = MaterialTheme.typography.titleSmall)
                    Text(
                        ruleConditionSummary(rule),
                        style = if (rule.name.isEmpty()) MaterialTheme.typography.titleSmall else MaterialTheme.typography.bodyMedium,
                    )
                    Text(ruleSummary(coreAccounts, rule))
                    val scope =
                        if (rule.accounts.isEmpty()) {
                            tr("kanban.allAccounts")
                        } else {
                            rule.accounts.joinToString(", ") { id -> coreAccounts.firstOrNull { it.id == id }?.let(::accountLabel) ?: id }
                        }
                    Text(scope)
                    Text(tr("rules.importReview"), style = MaterialTheme.typography.bodySmall)
                }
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            TextButton(
                enabled = source.isNotBlank() && !working,
                onClick = {
                    working = true
                    error = null
                    coroutines.launch {
                        if (rule == null) {
                            preview = parseRuleSource(source)
                            if (preview == null) error = invalid
                        } else {
                            val current = loadRules()
                            val saved = current?.let { saveRules(it + rule, it) }
                            if (saved == null) {
                                error = saveFailed
                            } else {
                                onRulesChanged(saved.rules)
                                if (saved.conflict) error = conflict else onDismiss()
                            }
                        }
                        working = false
                    }
                },
            ) { Text(tr(if (rule == null) "common.import" else "buttons.save")) }
        },
        dismissButton = {
            TextButton(enabled = !working, onClick = onDismiss) { Text(tr("buttons.cancel")) }
        },
    )
}

/** What to do with new mail that matches some conditions, each a card of its own. */
@Composable
internal fun MeronMobileState.RulesPage(
    modifier: Modifier = Modifier,
    onEditor: (RuleEditorBar?) -> Unit = {},
) {
    // Each save replaces the whole list, so nothing may start from a stale one:
    // not before the list has loaded, and not while another save is on its way.
    var rules by remember { mutableStateOf<List<Rule>?>(null) }
    var saving by remember { mutableStateOf(false) }
    var draft by remember { mutableStateOf(NEW_RULE) }
    var conditionRows by remember { mutableStateOf(listOf(conditionRow())) }
    var tags by remember { mutableStateOf("") }
    // The action rows showing, some perhaps without a value yet.
    var shownActions by remember { mutableStateOf(emptyList<String>()) }
    var timing by remember { mutableStateOf("now") }
    var amount by remember { mutableStateOf("") }
    var unit by remember { mutableStateOf("minutes") }
    var adding by remember { mutableStateOf(false) }
    var importOpen by remember { mutableStateOf(false) }
    // Apart from `draft.accounts`: turning "all" off starts with none picked,
    // which as a list would mean all of them.
    var scoped by remember { mutableStateOf(false) }
    // The rule waiting for a yes, and how much mail it would run on.
    var confirmRun by remember { mutableStateOf<Pair<Rule, RuleMatches>?>(null) }
    var confirmDelete by remember { mutableStateOf<Rule?>(null) }
    var runNotice by remember { mutableStateOf("") }
    var runStarted by remember { mutableStateOf<Int?>(null) }
    var status by remember { mutableStateOf(RuleStatus()) }
    var invalid by remember { mutableStateOf(false) }
    val coroutines = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    LaunchedEffect(syncedRulesRevision) {
        rules = loadRules()
        loadRuleStatus()?.let { status = it }
    }
    // Only while a run has work left.
    val runActive = status.running.isNotEmpty()
    LaunchedEffect(runActive) {
        while (runActive) {
            delay(RUN_POLL_MS)
            loadRuleStatus()?.let { status = it }
        }
    }
    val mailAccounts = coreAccounts.filterNot { accountSummaryIsRss(it) || it.needsReconnect }
    LaunchedEffect(mailAccounts.size) { mailAccounts.forEach { ensureAccountFolders(it.id) } }

    fun form(): List<Any> = listOf(draft, conditionRows, tags, shownActions, timing, amount, unit, scoped)
    // The form as it was opened, to tell whether closing it loses anything.
    var opened by remember { mutableStateOf(form()) }
    var confirmDiscard by remember { mutableStateOf(false) }

    fun reset() {
        draft = NEW_RULE
        conditionRows = listOf(conditionRow())
        tags = ""
        shownActions = emptyList()
        timing = "now"
        amount = ""
        unit = "minutes"
        scoped = false
        adding = false
        invalid = false
        opened = form()
    }

    fun save(
        next: suspend () -> List<Rule>?,
        onFailed: () -> Unit = {},
        onSaved: () -> Unit,
    ) {
        if (saving) return
        saving = true
        coroutines.launch {
            val saved = next()?.let { saveRules(it) }
            saving = false
            invalid = saved == null
            if (saved != null) {
                rules = saved
                onSaved()
            } else {
                onFailed()
            }
        }
    }

    fun changeConditions(
        rows: List<ConditionRow>,
        matchAny: Boolean,
    ) {
        conditionRows = rows
        draft = draft.copy(matchAny = matchAny)
        invalid = false
    }

    // Order matters: the first rule to move a message decides where it goes. The
    // new order shows at once, or a dropped row would jump back until the save.
    fun move(
        from: Int,
        to: Int,
    ) {
        val before = rules.orEmpty()
        if (saving || from == to || to !in before.indices) return
        val next = before.toMutableList().apply { add(to, removeAt(from)) }
        rules = next
        save({ next }, onFailed = { rules = before }) {}
    }

    fun change(next: Rule) {
        draft = next
        invalid = false
    }

    // A delayed choice starts from a typical amount rather than an empty, unsavable one.
    fun pickTiming(next: String) {
        if (next == "now") {
            amount = ""
        } else if (amount.isEmpty()) {
            amount = if (next == "age") "30" else "5"
            unit = if (next == "age") "days" else "minutes"
        }
        timing = next
        invalid = false
    }

    val failed = tr("rules.runFailed")
    val shareFailed = tr("rules.shareFailed")
    val nothing = tr("rules.runNothing")
    val nothingSent = tr("rules.runSentNothing")

    fun withoutBody(count: Int) = trs("rules.runWithoutBody", mapOf("count" to count.toString())).takeIf { count > 0 }
    confirmRun?.let { (rule, matches) ->
        val count = matches.count
        // Sending mail out can't be undone, so it is what the question is about.
        val message =
            when {
                rule.sent -> "rules.runSentConfirm"
                rule.forwardTo.isNotEmpty() -> "rules.runForwardConfirm"
                rule.moveTo == "trash" -> "rules.runTrashConfirm"
                else -> "rules.runConfirm"
            }
        MeronAlertDialog(
            onDismissRequest = { confirmRun = null },
            title = { Text(tr("rules.run")) },
            text = {
                val question = tr(message, mapOf("count" to count.toString(), "addresses" to rule.forwardTo))
                // A rule reading the body can't tell about mail whose body isn't here.
                val skipped = tr("rules.runWithoutBody", mapOf("count" to matches.withoutBody.toString())).takeIf { matches.withoutBody > 0 }
                // A folder condition reaches past the Inbox the question names.
                val folders =
                    rule.conditions
                        .filter { it.field == "folder" && !it.negate && it.value.isNotBlank() }
                        .map { it.value.trim() }
                        .filterNot { rule.sent || it.equals("inbox", ignoreCase = true) }
                        .distinct()
                val elsewhere = tr("rules.runFolders", mapOf("folders" to folders.joinToString(", "))).takeIf { folders.isNotEmpty() }
                Text(listOfNotNull(question, elsewhere, skipped).joinToString("\n"))
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmRun = null
                        coroutines.launch {
                            val ran = runRule(rule.id)
                            if (ran == null) runNotice = failed
                            runStarted = ran
                            loadRuleStatus()?.let { status = it }
                        }
                    },
                ) { Text(tr("rules.runAction")) }
            },
            dismissButton = { TextButton(onClick = { confirmRun = null }) { Text(tr("buttons.cancel")) } },
        )
    }

    val editing = draft.id.isNotEmpty()
    val chosenAccounts = draft.accounts.filter { id -> coreAccounts.any { it.id == id } }
    // Sent mail moved to another mail account comes only from the accounts
    // chosen, and never from that one: see `sent_move_allowed` in the core.
    // Local Folders, from a rule made on desktop, takes it from any account.
    val sentMoveProblem =
        draft.sent &&
            draft.moveTo == "folder" &&
            draft.folderAccount != LOCAL_FOLDERS_ACCOUNT &&
            (!scoped || chosenAccounts.isEmpty() || draft.folderAccount in chosenAccounts)
    confirmDelete?.let { rule ->
        MeronAlertDialog(
            onDismissRequest = { confirmDelete = null },
            title = { Text(tr("rules.delete")) },
            text = {
                val what = rule.name.ifEmpty { ruleConditionSummary(rule) }
                Text("$what\n${tr("rules.deleteConfirm")}")
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmDelete = null
                        save({ rules.orEmpty().filter { it.id != rule.id } }) {
                            if (draft.id == rule.id) reset()
                        }
                    },
                ) { Text(tr("buttons.delete")) }
            },
            dismissButton = { TextButton(onClick = { confirmDelete = null }) { Text(tr("buttons.cancel")) } },
        )
    }
    val formOpen = adding || editing
    // Adding or editing takes over the page, with the settings bar's back closing it.
    val editorTitle = if (formOpen) tr(if (editing) "rules.edit" else "rules.add") else null
    LaunchedEffect(editorTitle) { onEditor(editorTitle?.let { RuleEditorBar(it) { if (form() == opened) reset() else confirmDiscard = true } }) }
    DisposableEffect(Unit) { onDispose { onEditor(null) } }
    if (confirmDiscard) {
        DiscardRuleQuestion(onDismiss = { confirmDiscard = false }) {
            confirmDiscard = false
            reset()
        }
    }
    val delay = delaySeconds(timing, amount, unit)
    val scroll = rememberScrollState()
    // The editor and the list are different pages: neither opens partway down.
    LaunchedEffect(formOpen) { scroll.scrollTo(0) }
    val openEdit: (Rule) -> Unit = { rule ->
        conditionRows = rule.conditions.map { conditionRow(it) }
        draft = rule
        val (ruleAmount, ruleUnit) = splitDelay(rule.delaySeconds)
        timing = if (rule.trigger == "arrival" && rule.delaySeconds == 0L) "now" else rule.trigger
        amount = if (timing == "now") "" else ruleAmount
        unit = ruleUnit
        tags = rule.tags.joinToString(", ")
        shownActions = ruleActions(rule, tags)
        scoped = rule.accounts.isNotEmpty()
        adding = false
        invalid = false
        opened = form()
    }

    if (importOpen) {
        RuleImportDialog(
            onRulesChanged = { rules = it },
            onDismiss = { importOpen = false },
        )
    }

    Column(
        modifier.verticalScroll(scroll).padding(horizontal = 16.dp).padding(top = if (formOpen) 0.dp else 8.dp, bottom = 16.dp),
        // Connected rows supply their own thin gaps; page spacing would also
        // be inserted on both sides of every divider Spacer.
        verticalArrangement = Arrangement.spacedBy(if (formOpen) 0.dp else 10.dp),
    ) {
        if (formOpen && deviceSync.status.enabled) {
            LaunchedEffect(Unit) { readOrKeep(Unit) { deviceSync.refreshDetails() } }
            val forwarding = deviceSync.configuration?.forwardingDevice
            if (forwarding != null) {
                val device = deviceSync.devices.firstOrNull { it.id == forwarding }?.label ?: forwarding
                Text(tr("sync.rules.forwardsFrom", mapOf("device" to device)), modifier = Modifier.padding(vertical = 8.dp))
            }
        }
        if (!formOpen) {
            if (rules?.isEmpty() == true) {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.surface,
                    tonalElevation = 1.dp,
                    modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp),
                ) {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(24.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Icon(
                            Icons.Filled.FilterList,
                            contentDescription = null,
                            modifier = Modifier.size(40.dp),
                            tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
                        )
                        Text(
                            tr("rules.empty"),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            val notice = runStarted?.let { tr("rules.runStarted", mapOf("count" to it.toString())) } ?: runNotice
            if (notice.isNotEmpty()) {
                Surface(
                    shape = RoundedCornerShape(8.dp),
                    color = MaterialTheme.colorScheme.primaryContainer,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        notice,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onPrimaryContainer,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    )
                }
            }
            val known = { id: String -> coreAccounts.any { it.id == id } }
            // The labels are read here: accessibility actions run outside composition.
            val moveUp = tr("rules.moveUp")
            val moveDown = tr("rules.moveDown")
            val reorder = tr("common.dragToReorder")
            ReorderableColumn(
                list = rules.orEmpty(),
                onSettle = ::move,
                onMove = { haptics.performHapticFeedback(HapticFeedbackType.SegmentFrequentTick) },
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) { at, rule, dragging ->
                key(rule.id) {
                    val left = status.running[rule.id]
                    val failure = status.log.firstOrNull { it.ruleId == rule.id }?.takeIf { it.failed }
                    // A rule keeps a removed account until edited, so that it says what
                    // is wrong instead of quietly becoming a different rule.
                    val lost = (rule.accounts + rule.copyAccount + rule.folderAccount).any { it.isNotEmpty() && !known(it) }
                    ReorderableItem {
                        Column(modifier = Modifier.fillMaxWidth()) {
                            Surface(
                                shape = connectedShape(ConnectedPosition.First),
                                color = if (dragging) MaterialTheme.colorScheme.surfaceContainerHigh else MaterialTheme.colorScheme.surface,
                                tonalElevation = if (dragging) 6.dp else 1.dp,
                                shadowElevation = if (dragging) 4.dp else 0.dp,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.fillMaxWidth().padding(start = 6.dp, end = 14.dp, top = 8.dp, bottom = 8.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Icon(
                                        Icons.Filled.DragHandle,
                                        contentDescription = null,
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.7f),
                                        modifier =
                                            Modifier
                                                .draggableHandle(
                                                    enabled = !saving,
                                                    onDragStarted = {
                                                        haptics.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate)
                                                    },
                                                ).semantics {
                                                    contentDescription = reorder
                                                    // A drag can't be performed from a screen reader.
                                                    customActions =
                                                        listOfNotNull(
                                                            CustomAccessibilityAction(moveUp) {
                                                                move(at, at - 1)
                                                                true
                                                            }.takeIf { at > 0 },
                                                            CustomAccessibilityAction(moveDown) {
                                                                move(at, at + 1)
                                                                true
                                                            }.takeIf { at < rules.orEmpty().lastIndex },
                                                        )
                                                }.padding(start = 4.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                                    )
                                    Column(
                                        modifier =
                                            Modifier
                                                .weight(1f)
                                                .clip(RoundedCornerShape(8.dp))
                                                .clickable(enabled = !saving) { openEdit(rule) }
                                                .padding(vertical = 2.dp),
                                        verticalArrangement = Arrangement.spacedBy(3.dp),
                                    ) {
                                        Row(
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            rule.accounts.forEach { id ->
                                                val account = coreAccounts.firstOrNull { it.id == id }
                                                AccountBadgeAvatar(
                                                    label = account?.let(::accountLabel) ?: id,
                                                    avatarUrl = account?.avatarUrl.orEmpty(),
                                                    size = 18.dp,
                                                )
                                            }
                                            Text(
                                                rule.name.ifEmpty { ruleConditionSummary(rule) },
                                                style = MaterialTheme.typography.titleSmall,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                        if (rule.name.isNotEmpty()) {
                                            Text(
                                                ruleConditionSummary(rule),
                                                style = MaterialTheme.typography.bodySmall,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                        Text(
                                            ruleSummary(mailAccounts, rule),
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (left != null) {
                                            Text(
                                                tr("rules.runLeft", mapOf("count" to left.toString())),
                                                style = MaterialTheme.typography.labelSmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            )
                                        }
                                        if (lost) {
                                            Text(
                                                tr("rules.accountGone"),
                                                style = MaterialTheme.typography.labelSmall,
                                                color = MaterialTheme.colorScheme.error,
                                            )
                                        }
                                        if (failure != null) {
                                            Text(
                                                "${tr("rules.lastFailed")}: ${failure.detail}",
                                                style = MaterialTheme.typography.labelSmall,
                                                color = MaterialTheme.colorScheme.error,
                                                maxLines = 2,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                    Switch(
                                        checked = !rule.disabled,
                                        enabled = !saving && !(rule.disabled && lost),
                                        onCheckedChange = { on ->
                                            save({ rules.orEmpty().map { if (it.id == rule.id) it.copy(disabled = !on) else it } }) {}
                                        },
                                        colors = settingsSwitchColors(),
                                        modifier = Modifier.padding(start = 8.dp),
                                    )
                                }
                            }
                            Spacer(Modifier.height(CONNECTED_GAP))
                            Surface(
                                shape = connectedShape(ConnectedPosition.Last),
                                color = if (dragging) MaterialTheme.colorScheme.surfaceContainerHigh else MaterialTheme.colorScheme.surface,
                                tonalElevation = if (dragging) 6.dp else 1.dp,
                                shadowElevation = if (dragging) 4.dp else 0.dp,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.End,
                                    modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 2.dp),
                                ) {
                                    if (left != null) {
                                        TextButton(
                                            onClick = {
                                                coroutines.launch {
                                                    if (!stopRule(rule.id)) runNotice = failed
                                                    loadRuleStatus()?.let { status = it }
                                                }
                                            },
                                        ) {
                                            Icon(Icons.Filled.Stop, contentDescription = null, modifier = Modifier.size(16.dp))
                                            Spacer(Modifier.width(4.dp))
                                            Text(tr("rules.stop"))
                                        }
                                    } else {
                                        TextButton(
                                            enabled = !saving && !rule.disabled,
                                            onClick = {
                                                coroutines.launch {
                                                    val matches = ruleMatches(rule.id)
                                                    runStarted = null
                                                    when {
                                                        matches == null -> {
                                                            runNotice = failed
                                                        }

                                                        matches.count == 0 -> {
                                                            runNotice =
                                                                listOfNotNull(
                                                                    if (rule.sent) nothingSent else nothing,
                                                                    withoutBody(matches.withoutBody),
                                                                ).joinToString(" ")
                                                        }

                                                        else -> {
                                                            confirmRun = rule to matches
                                                        }
                                                    }
                                                }
                                            },
                                        ) {
                                            Icon(Icons.Filled.PlayArrow, contentDescription = null, modifier = Modifier.size(16.dp))
                                            Spacer(Modifier.width(4.dp))
                                            Text(tr("rules.runAction"))
                                        }
                                    }
                                    IconButton(
                                        onClick = {
                                            coroutines.launch {
                                                ruleSource(rule)?.let(mobileHost::shareText) ?: run { runNotice = shareFailed }
                                            }
                                        },
                                    ) {
                                        Icon(Icons.Filled.Share, contentDescription = tr("rules.share"), modifier = Modifier.size(16.dp))
                                    }
                                    TextButton(
                                        enabled = !saving,
                                        onClick = { openEdit(rule) },
                                    ) {
                                        Icon(Icons.Filled.Edit, contentDescription = null, modifier = Modifier.size(16.dp))
                                        Spacer(Modifier.width(4.dp))
                                        Text(tr("buttons.edit"))
                                    }
                                    TextButton(
                                        enabled = !saving,
                                        onClick = { confirmDelete = rule },
                                    ) {
                                        Icon(
                                            Icons.Filled.Delete,
                                            contentDescription = null,
                                            modifier = Modifier.size(16.dp),
                                            tint = MaterialTheme.colorScheme.error,
                                        )
                                        Spacer(Modifier.width(4.dp))
                                        Text(tr("buttons.delete"), color = MaterialTheme.colorScheme.error)
                                    }
                                }
                            }
                        }
                    }
                }
            }

            Surface(
                onClick = { adding = true },
                enabled = rules != null && !saving,
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surface,
                tonalElevation = 1.dp,
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        Icons.Filled.Add,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurface,
                        modifier = Modifier.size(20.dp),
                    )
                    Spacer(Modifier.width(16.dp))
                    Text(
                        tr("rules.add"),
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                }
            }
            OutlinedButton(
                enabled = rules != null && !saving,
                onClick = { importOpen = true },
                modifier = Modifier.fillMaxWidth(),
            ) { Text(tr("rules.import")) }
        } else {
            OutlinedTextField(
                value = draft.name,
                onValueChange = { change(draft.copy(name = it)) },
                singleLine = true,
                label = { Text(tr("rules.name")) },
                placeholder = { Text(tr("rules.namePlaceholder")) },
                modifier = Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 16.dp),
            )
            SettingsSectionLabel(
                tr("rules.when"),
                hint =
                    listOfNotNull(
                        tr("rules.queryHint"),
                        if (conditionRows.any { it.condition.takesList && !it.condition.regex }) tr("rules.valuesHint") else null,
                        if (conditionRows.any { it.condition.field == "to" }) tr("rules.toHint") else null,
                        if (conditionRows.any { it.condition.field == "participant" }) tr("rules.participantHint") else null,
                        if (conditionRows.any { it.condition.regex }) tr("rules.patternHint") else null,
                    ).joinToString("\n"),
                first = true,
            )
            if (mailAccounts.size > 1 || scoped) {
                val allPos = if (scoped) ConnectedPosition.First else ConnectedPosition.Single
                Surface(
                    shape = connectedShape(allPos),
                    color = MaterialTheme.colorScheme.surface,
                    tonalElevation = 1.dp,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    SettingsToggleRow(
                        icon = Icons.Filled.Person,
                        title = tr("kanban.allAccounts"),
                        checked = !scoped,
                        onToggle = {
                            scoped = !scoped
                            change(draft.copy(accounts = emptyList()))
                        },
                    )
                }
                if (scoped) {
                    mailAccounts.forEachIndexed { index, account ->
                        Spacer(Modifier.height(CONNECTED_GAP))
                        val picked = account.id in draft.accounts
                        val pos = if (index == mailAccounts.lastIndex) ConnectedPosition.Last else ConnectedPosition.Middle
                        Surface(
                            shape = connectedShape(pos),
                            color = MaterialTheme.colorScheme.surface,
                            tonalElevation = 1.dp,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            SettingsToggleRow(
                                icon = Icons.Filled.Person,
                                title = accountLabel(account),
                                checked = picked,
                                onToggle = {
                                    change(draft.copy(accounts = if (picked) draft.accounts - account.id else draft.accounts + account.id))
                                },
                                leading = {
                                    AccountBadgeAvatar(
                                        label = accountLabel(account),
                                        avatarUrl = account.avatarUrl,
                                        size = 24.dp,
                                        fallbackIcon = accountAvatarFallbackIcon(account),
                                    )
                                },
                            )
                        }
                    }
                }
                Spacer(Modifier.height(16.dp))
            }

            Surface(
                shape = connectedShape(ConnectedPosition.Single),
                color = MaterialTheme.colorScheme.surface,
                tonalElevation = 1.dp,
                modifier = Modifier.fillMaxWidth(),
            ) {
                SettingsToggleRow(
                    icon = Icons.AutoMirrored.Filled.Send,
                    title = tr("rules.direction.sent"),
                    checked = draft.sent,
                    onToggle = {
                        // Sent mail only leaves its account, and is acted on at once: what
                        // such a rule can't do is dropped, not just hidden, or the save is refused.
                        if (draft.sent) {
                            change(draft.copy(sent = false))
                        } else {
                            pickTiming("now")
                            // Sent mail is always in Sent, and acted on before its body is here.
                            conditionRows = conditionRows.filterNot { it.condition.readsBody || it.condition.field == "folder" }
                            val keepMove = sentMoveKept(draft)
                            shownActions = shownActions - NOT_FOR_SENT.toSet() - setOfNotNull("move".takeUnless { keepMove })
                            val moved = if (keepMove) draft else draft.copy(moveTo = "", folder = "", folderAccount = "")
                            change(moved.copy(sent = true, markRead = false, forwardTo = ""))
                        }
                    },
                )
            }
            if (draft.sent) {
                Text(
                    tr("rules.sentHint"),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 4.dp, vertical = 6.dp),
                )
            }
            Spacer(Modifier.height(16.dp))

            RuleConditionsEditor(conditionRows, draft.matchAny, draft.sent, ::changeConditions)

            if (!draft.sent) {
                SettingsSectionLabel(tr("rules.timing"), hint = tr("rules.timingHint"))
                Surface(
                    shape = connectedShape(if (timing == "now") ConnectedPosition.Single else ConnectedPosition.First),
                    color = MaterialTheme.colorScheme.surface,
                    tonalElevation = 1.dp,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Box(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp)) {
                        RuleTargetRow(
                            title = tr("rules.runWhen"),
                            value = tr("rules.timing.$timing"),
                            accounts = emptyList(),
                            options = TIMINGS.map { option -> tr("rules.timing.$option") to { pickTiming(option) } },
                            onPick = { _, _ -> },
                        )
                    }
                }
                if (timing != "now") {
                    Spacer(Modifier.height(CONNECTED_GAP))
                    Surface(
                        shape = connectedShape(ConnectedPosition.Last),
                        color = MaterialTheme.colorScheme.surface,
                        tonalElevation = 1.dp,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(16.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            OutlinedTextField(
                                value = amount,
                                onValueChange = {
                                    amount = it
                                    invalid = false
                                },
                                isError = delay == null,
                                singleLine = true,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                                label = { Text(tr(if (timing == "age") "rules.age" else "rules.wait")) },
                                modifier = Modifier.weight(1f),
                            )
                            var unitMenu by remember { mutableStateOf(false) }
                            Box {
                                OutlinedButton(
                                    onClick = { unitMenu = true },
                                    shape = RoundedCornerShape(8.dp),
                                    modifier = Modifier.height(56.dp),
                                ) {
                                    Text(tr("rules.unit.$unit"))
                                    Spacer(Modifier.width(4.dp))
                                    Icon(Icons.Filled.ArrowDropDown, contentDescription = null)
                                }
                                MeronDropdownMenu(expanded = unitMenu, onDismissRequest = { unitMenu = false }) {
                                    UNITS.forEach { option ->
                                        DropdownMenuItem(
                                            text = { Text(tr("rules.unit.$option")) },
                                            onClick = {
                                                unit = option
                                                unitMenu = false
                                            },
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }

            SettingsSectionLabel(tr("rules.then"))
            RuleActionsEditor(draft, tags, shownActions, mailAccounts) { next, nextTags, shown ->
                change(next)
                tags = nextTags
                shownActions = shown
            }

            if (!draft.sent && draft.forwardTo.isNotBlank()) {
                Text(
                    tr("rules.forwardHint"),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 4.dp),
                )
            }
            if (draft.sent && draft.moveTo == "folder" && draft.folderAccount != LOCAL_FOLDERS_ACCOUNT) {
                Text(
                    tr(if (sentMoveProblem) "rules.sentMoveScope" else "rules.sentMoveHint"),
                    style = MaterialTheme.typography.bodySmall,
                    color = if (sentMoveProblem) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 4.dp),
                )
            }
            if (draft.moveTo == "trash") {
                Text(
                    tr(if (conditionRows.any { it.condition.isSet() }) "rules.trashHint" else "rules.trashAllHint"),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(horizontal = 4.dp),
                )
            }
            if (invalid) {
                Text(
                    tr("rules.invalid"),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(horizontal = 4.dp),
                )
            }
            Spacer(Modifier.height(16.dp))
            Row(
                Modifier.fillMaxWidth().padding(vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                OutlinedButton(
                    onClick = ::reset,
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(16.dp),
                ) {
                    Text(tr("buttons.cancel"))
                }
                Button(
                    enabled =
                        !saving && rules != null && !(scoped && chosenAccounts.isEmpty()) && delay != null && !sentMoveProblem,
                    onClick = {
                        // As it stands now: Cancel stays available during the save.
                        val submitted =
                            draft.copy(
                                trigger = if (timing == "now") "arrival" else timing,
                                delaySeconds = delay ?: return@Button,
                            )
                        // A row left blank is no condition at all.
                        val conditions = conditionRows.map { it.condition }.filter { it.isSet() }
                        val accounts = chosenAccounts
                        val tagList = tags.split(",").map(String::trim).filter(String::isNotEmpty)
                        val current = rules.orEmpty()
                        save({
                            val rule = submitted.copy(conditions = conditions, tags = tagList, accounts = accounts)
                            // Editing doesn't turn a rule on or off.
                            val live = rules.orEmpty().firstOrNull { it.id == rule.id }
                            val edited = rule.copy(disabled = live?.disabled ?: rule.disabled)
                            if (editing) current.map { if (it.id == rule.id) edited else it } else current + rule
                        }, onSaved = ::reset)
                    },
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(16.dp),
                ) {
                    Text(if (editing) tr("buttons.save") else tr("rules.add"))
                }
            }
        }

        if (!formOpen && status.log.isNotEmpty()) {
            val logItems = status.log.take(ACTIVITY_SHOWN)
            Column {
                SettingsSectionLabel(tr("rules.activity"))
                logItems.forEachIndexed { index, entry ->
                    if (index > 0) Spacer(Modifier.height(CONNECTED_GAP))
                    val pos =
                        when {
                            logItems.size == 1 -> ConnectedPosition.Single
                            index == 0 -> ConnectedPosition.First
                            index == logItems.lastIndex -> ConnectedPosition.Last
                            else -> ConnectedPosition.Middle
                        }
                    Surface(
                        shape = connectedShape(pos),
                        color = MaterialTheme.colorScheme.surface,
                        tonalElevation = 1.dp,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                entry.subject.ifEmpty { tr("rules.activityRun", mapOf("count" to entry.count.toString())) },
                                modifier = Modifier.weight(1f),
                                style = MaterialTheme.typography.bodyMedium,
                                color = if (entry.failed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                formatRelativeTime(entry.at),
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
    }
}
