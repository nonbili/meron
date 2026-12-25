package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Category
import androidx.compose.material.icons.filled.DirectionsCar
import androidx.compose.material.icons.filled.EmojiEmotions
import androidx.compose.material.icons.filled.EmojiEvents
import androidx.compose.material.icons.filled.Flag
import androidx.compose.material.icons.filled.Lightbulb
import androidx.compose.material.icons.filled.Pets
import androidx.compose.material.icons.filled.Restaurant
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SecondaryTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/** The sections' tabs, the desktop's. */
private val SectionIcons =
    mapOf(
        "recent" to Icons.Filled.Schedule,
        "smileys" to Icons.Filled.EmojiEmotions,
        "animals" to Icons.Filled.Pets,
        "food" to Icons.Filled.Restaurant,
        "travel" to Icons.Filled.DirectionsCar,
        "activities" to Icons.Filled.EmojiEvents,
        "objects" to Icons.Filled.Lightbulb,
        "symbols" to Icons.Filled.Category,
        "flags" to Icons.Filled.Flag,
    )

/** Every emoji to react to a mail with, behind the usual ones of its menu. */
@Composable
internal fun MailEmojiPicker(state: MeronMobileState) {
    val message = state.emojiPickerMessage ?: return
    EmojiPickerSheet(
        state = state,
        mine = shownReactions(message, LocalOwnReactions.current).filter { it.outgoing }.map { it.emoji },
        byMail = true,
        onDismiss = { state.emojiPickerMessage = null },
        onPick = { state.reactToMessage(message, it) },
    )
}

/** Every emoji to react with, but for those that are [mine] already. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun EmojiPickerSheet(
    state: MeronMobileState,
    mine: List<String>,
    /** Whether the reaction goes out as an email. */
    byMail: Boolean,
    onDismiss: () -> Unit,
    onPick: (String) -> Unit,
) {
    MeronModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        EmojiPicker(mine, state.recentReactions, byMail) { emoji ->
            onDismiss()
            state.rememberReaction(emoji)
            onPick(emoji)
        }
    }
}

@Composable
private fun EmojiPicker(
    mine: List<String>,
    recent: List<String>,
    byMail: Boolean,
    onPick: (String) -> Unit,
) {
    var categories by remember { mutableStateOf(emptyList<EmojiCategory>()) }
    var query by remember { mutableStateOf("") }
    val grid = rememberLazyGridState()
    LaunchedEffect(Unit) {
        try {
            categories = loadEmoji()
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Log.w("MeronReactions", "emoji list unavailable", error)
        }
    }
    // The best matches come first, and clearing the search starts over.
    LaunchedEffect(query) { grid.scrollToItem(0) }
    val searching = query.isNotBlank()
    val found = remember(categories, query) { if (searching) searchEmoji(categories, query) else emptyList() }
    val sections =
        remember(categories, recent) {
            // A name for screen readers comes from the list.
            val known = categories.flatMap { it.emoji }.associateBy { it.emoji }
            val used = recent.mapNotNull { known[it] }
            listOfNotNull(EmojiCategory("recent", used).takeIf { used.isNotEmpty() }) + categories
        }
    Column(Modifier.fillMaxWidth().fillMaxHeight(SHEET_HEIGHT).padding(horizontal = 12.dp)) {
        OutlinedTextField(
            value = query,
            onValueChange = { query = it },
            singleLine = true,
            placeholder = { Text(tr("chat.emoji.search")) },
            leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
            modifier = Modifier.fillMaxWidth(),
        )
        if (!searching) SectionTabs(sections, grid)
        if (searching && found.isEmpty() && categories.isNotEmpty()) {
            Text(
                tr("chat.emoji.none"),
                textAlign = TextAlign.Center,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.fillMaxWidth().weight(1f).padding(vertical = 32.dp),
            )
        } else {
            LazyVerticalGrid(
                columns = GridCells.Adaptive(REACTION_CELL),
                state = grid,
                modifier = Modifier.fillMaxWidth().weight(1f).padding(top = 4.dp),
            ) {
                if (searching) {
                    items(found, key = { it.emoji }) { EmojiCell(it.emoji, it.name, it.emoji in mine, onPick) }
                } else {
                    sections.forEach { section ->
                        item(key = section.id, span = { GridItemSpan(maxLineSpan) }) {
                            Text(
                                tr("chat.emoji.${section.id}"),
                                style = MaterialTheme.typography.labelLarge,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(start = 8.dp, top = 12.dp, bottom = 4.dp).semantics { heading() },
                            )
                        }
                        items(section.emoji, key = { "${section.id} ${it.emoji}" }) {
                            EmojiCell(it.emoji, it.name, it.emoji in mine, onPick)
                        }
                    }
                }
            }
        }
        if (byMail) ReactionNote(Modifier.padding(horizontal = 8.dp, vertical = 8.dp))
    }
}

private const val SHEET_HEIGHT = 0.75f

/** The sections as tabs: the one at the top of the grid is lit, and each scrolls to its own. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SectionTabs(
    sections: List<EmojiCategory>,
    grid: LazyGridState,
) {
    // Its height is kept while the emoji are read.
    if (sections.isEmpty()) return Spacer(Modifier.height(REACTION_CELL))
    val scope = rememberCoroutineScope()
    // Where each begins in the grid: those before it are a heading and their emoji each.
    val starts = remember(sections) { sections.runningFold(0) { at, section -> at + section.emoji.size + 1 }.dropLast(1) }
    val current by remember(starts, grid) {
        derivedStateOf {
            // The last may be too short to reach the top.
            val atEnd = grid.canScrollBackward && !grid.canScrollForward
            if (atEnd) starts.lastIndex else starts.indexOfLast { it <= grid.firstVisibleItemIndex }.coerceAtLeast(0)
        }
    }
    SecondaryTabRow(selectedTabIndex = current, containerColor = Color.Transparent) {
        sections.forEachIndexed { index, section ->
            val label = tr("chat.emoji.${section.id}")
            Tab(
                selected = index == current,
                onClick = { scope.launch { grid.scrollToItem(starts[index]) } },
                unselectedContentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.height(REACTION_CELL),
            ) {
                Icon(SectionIcons[section.id] ?: Icons.Filled.EmojiEmotions, contentDescription = label)
            }
        }
    }
}
