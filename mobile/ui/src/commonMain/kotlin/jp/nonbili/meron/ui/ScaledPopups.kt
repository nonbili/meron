package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetState
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties

// Material's dialogs, menus and sheets, drawn at the app text size.
//
// Each of these composes in a window of its own, and that window's density is
// the platform's, so the scaled density the theme provides at the root stops at
// its edge. These pass their content through ProvideAppFontScale again; use
// them in place of the Material originals. Only the parameters the app uses are
// carried over.

@Composable
internal fun MeronAlertDialog(
    onDismissRequest: () -> Unit,
    confirmButton: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    dismissButton: (@Composable () -> Unit)? = null,
    icon: (@Composable () -> Unit)? = null,
    title: (@Composable () -> Unit)? = null,
    text: (@Composable () -> Unit)? = null,
) {
    AlertDialog(
        onDismissRequest = onDismissRequest,
        confirmButton = { ProvideAppFontScale(confirmButton) },
        modifier = modifier,
        dismissButton = dismissButton?.let { { ProvideAppFontScale(it) } },
        icon = icon?.let { { ProvideAppFontScale(it) } },
        title = title?.let { { ProvideAppFontScale(it) } },
        text = text?.let { { ProvideAppFontScale(it) } },
    )
}

@Composable
internal fun MeronDropdownMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    offset: DpOffset = DpOffset(0.dp, 0.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = onDismissRequest,
        modifier = modifier,
        offset = offset,
    ) {
        ProvideAppFontScale { content() }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MeronModalBottomSheet(
    onDismissRequest: () -> Unit,
    sheetState: SheetState = rememberModalBottomSheetState(),
    containerColor: Color = BottomSheetDefaults.ContainerColor,
    content: @Composable ColumnScope.() -> Unit,
) {
    ModalBottomSheet(
        onDismissRequest = onDismissRequest,
        sheetState = sheetState,
        containerColor = containerColor,
    ) {
        ProvideAppFontScale { content() }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MeronDatePickerDialog(
    onDismissRequest: () -> Unit,
    confirmButton: @Composable () -> Unit,
    dismissButton: (@Composable () -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    DatePickerDialog(
        onDismissRequest = onDismissRequest,
        confirmButton = { ProvideAppFontScale(confirmButton) },
        dismissButton = dismissButton?.let { { ProvideAppFontScale(it) } },
    ) {
        ProvideAppFontScale { content() }
    }
}

@Composable
internal fun MeronDialog(
    onDismissRequest: () -> Unit,
    properties: DialogProperties = DialogProperties(),
    content: @Composable () -> Unit,
) {
    Dialog(onDismissRequest = onDismissRequest, properties = properties) {
        ProvideAppFontScale(content)
    }
}
