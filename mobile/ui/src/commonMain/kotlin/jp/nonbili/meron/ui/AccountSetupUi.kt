package jp.nonbili.meron.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.input.KeyboardActionHandler
import androidx.compose.foundation.text.input.OutputTransformation
import androidx.compose.foundation.text.input.TextFieldBuffer
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Email
import androidx.compose.material.icons.filled.RssFeed
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LeadingIconTab
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SecondaryTabRow
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.RssFeedSettings
import jp.nonbili.meron.ui.resources.Res
import jp.nonbili.meron.ui.resources.ic_google_g
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.painterResource

/** The pages for adding an account, in the order of the desktop's tabs. */
internal enum class AddAccountSection { Mail, Chat, Rss }

internal enum class MailSecurity {
    TLS,
    STARTTLS,
    NONE,
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AddAccountScreen(
    onBack: () -> Unit,
    initialSection: AddAccountSection,
    /** The form is fixing an existing account's credentials, not adding one. */
    reconnecting: Boolean,
    /** The same for a chat account: there is nothing else to pick. */
    signingInAgain: Boolean,
    /** Mailboxes are on a Meron server's own mail servers only. */
    mailServersFixed: Boolean,
    displayName: String,
    onDisplayNameChange: (String) -> Unit,
    senderName: String,
    onSenderNameChange: (String) -> Unit,
    email: String,
    onEmailChange: (String) -> Unit,
    username: String,
    onUsernameChange: (String) -> Unit,
    password: String,
    onPasswordChange: (String) -> Unit,
    host: String,
    onHostChange: (String) -> Unit,
    imapPort: String,
    onImapPortChange: (String) -> Unit,
    imapSecurity: MailSecurity,
    onImapSecurityChange: (MailSecurity) -> Unit,
    smtpHost: String,
    onSmtpHostChange: (String) -> Unit,
    smtpPort: String,
    onSmtpPortChange: (String) -> Unit,
    smtpSecurity: MailSecurity,
    onSmtpSecurityChange: (MailSecurity) -> Unit,
    serverSettingsOpen: Boolean,
    onServerSettingsOpenChange: (Boolean) -> Unit,
    onAutodiscover: () -> Unit,
    onEmailBlur: () -> Unit,
    onAddPassword: () -> Unit,
    oauthAuthorizationCode: String,
    onLaunchOAuth: () -> Unit,
    onConnectGoogleDeviceAccount: () -> Unit,
    onConnectGoogleInBrowser: (() -> Unit)?,
    rssFeedUrl: String,
    onRssFeedUrlChange: (String) -> Unit,
    rssDisplayName: String,
    onRssDisplayNameChange: (String) -> Unit,
    rssAccountAdding: Boolean,
    onAddRss: (RssFeedSettings?) -> Unit,
    /** Signs in to a chat service, where there are any. Told whether it is the
     *  page on screen, as it is kept while another is. */
    chatPanel: (@Composable (shown: Boolean) -> Unit)? = null,
    snackbarHost: @Composable () -> Unit = {},
) {
    val sections =
        if (signingInAgain) {
            listOf(AddAccountSection.Chat)
        } else {
            AddAccountSection.entries.filter { it != AddAccountSection.Chat || chatPanel != null }
        }
    val initialPage = sections.indexOf(initialSection).coerceAtLeast(0)
    val currentSections by rememberUpdatedState(sections)
    val pagerState = rememberPagerState(initialPage = initialPage) { currentSections.size }
    var feedSettings by remember { mutableStateOf(RssFeedSettings()) }

    LaunchedEffect(initialSection) {
        pagerState.scrollToPage(initialPage)
    }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        snackbarHost = snackbarHost,
        topBar = {
            TopAppBar(
                colors = canvasAppBarColors(),
                title = {
                    Text(
                        when {
                            signingInAgain -> chatText("signInAgain")
                            reconnecting -> tr("accounts.actions.reconnectAccountTitle")
                            else -> tr("accounts.actions.addAccount")
                        },
                    )
                },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("buttons.back"))
                    }
                },
            )
        },
    ) { innerPadding ->
        Column(
            modifier =
                Modifier
                    .fillMaxSize()
                    .padding(innerPadding)
                    .consumeWindowInsets(innerPadding),
        ) {
            if (sections.size > 1) {
                AddAccountTabs(sections, pagerState)
            }

            HorizontalPager(
                state = pagerState,
                // A server may say late that it has chats: stay on the same page.
                key = { sections[it] },
                // Every page is kept: one that goes gives up signing in to a chat
                // service, and so loses a code already sent.
                beyondViewportPageCount = sections.size - 1,
                modifier =
                    Modifier
                        .fillMaxSize()
                        .weight(1f)
                        .imePadding(),
            ) { page ->
                val pageListState = rememberLazyListState()
                LazyColumn(
                    modifier = Modifier.fillMaxSize().appScrollbar(pageListState),
                    state = pageListState,
                    contentPadding = PaddingValues(16.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    when (sections[page]) {
                        AddAccountSection.Mail -> {
                            if (!mailServersFixed) {
                                item {
                                    SetupCard(title = "") {
                                        Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                                            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                                                OAuthSignInButton(
                                                    label = trf("accounts.oauth.signInWithProvider", tr("accounts.providers.googleName")),
                                                    provider = "google",
                                                    onClick = onConnectGoogleDeviceAccount,
                                                )
                                                // The Google button picks one of the device's
                                                // accounts; this keeps the mailbox off the device.
                                                if (onConnectGoogleInBrowser != null) {
                                                    TextButton(onClick = onConnectGoogleInBrowser) {
                                                        Text(tr("accounts.oauth.signInWithBrowser"))
                                                    }
                                                }
                                            }
                                            OAuthSignInButton(
                                                label = trf("accounts.oauth.signInWithProvider", tr("accounts.providers.outlookName")),
                                                provider = "outlook",
                                                onClick = onLaunchOAuth,
                                            )
                                        }
                                        if (oauthAuthorizationCode.isNotBlank()) {
                                            Text(
                                                tr("accounts.oauth.finishingSignIn"),
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.primary,
                                            )
                                        }
                                    }
                                }
                                item { OrDivider() }
                            }
                            item {
                                // What signs in first, as on desktop; the name only
                                // Meron shows waits with the server settings.
                                SetupCard(title = "") {
                                    SetupField(email, onEmailChange, tr("accounts.fields.emailAddress"), onFocusLost = onEmailBlur)
                                    SetupField(password, onPasswordChange, tr("accounts.fields.password"), isPassword = true)
                                    SetupField(senderName, onSenderNameChange, tr("accounts.fields.senderNameOutgoing"))
                                    if (!mailServersFixed) {
                                        OutlinedButton(onClick = onAutodiscover, modifier = Modifier.fillMaxWidth()) {
                                            Text(tr("mobile.accounts.findMailSettings"))
                                        }
                                    }
                                    TextButton(
                                        onClick = { onServerSettingsOpenChange(!serverSettingsOpen) },
                                        modifier = Modifier.align(Alignment.Start),
                                    ) {
                                        Text(tr("accounts.advancedServerSettings"))
                                    }
                                    if (serverSettingsOpen) {
                                        SetupField(displayName, onDisplayNameChange, tr("accounts.fields.displayNameMeronOnly"))
                                        // The server's own mail servers: it says which.
                                        if (!mailServersFixed) {
                                            SetupField(username, onUsernameChange, tr("accounts.fields.username"))
                                            SetupField(host, onHostChange, tr("accounts.fields.imapHost"))
                                            SetupField(imapPort, onImapPortChange, tr("accounts.fields.imapPort"))
                                            MailSecuritySelector(
                                                label = tr("accounts.fields.imapSecurity"),
                                                security = imapSecurity,
                                                onSecurityChange = onImapSecurityChange,
                                            )
                                            SetupField(smtpHost, onSmtpHostChange, tr("accounts.fields.smtpHost"))
                                            SetupField(smtpPort, onSmtpPortChange, tr("accounts.fields.smtpPort"))
                                            MailSecuritySelector(
                                                label = tr("accounts.fields.smtpSecurity"),
                                                security = smtpSecurity,
                                                onSecurityChange = onSmtpSecurityChange,
                                            )
                                        }
                                    }
                                    Button(onClick = onAddPassword, modifier = Modifier.fillMaxWidth()) {
                                        Text(tr(if (reconnecting) "accounts.actions.reconnectAccount" else "accounts.actions.addAccount"))
                                    }
                                }
                            }
                        }

                        AddAccountSection.Chat -> {
                            item { chatPanel?.invoke(pagerState.currentPage == page) }
                        }

                        AddAccountSection.Rss -> {
                            item {
                                SetupCard(title = "") {
                                    SetupField(rssDisplayName, onRssDisplayNameChange, tr("accounts.fields.accountName"))
                                    SetupField(rssFeedUrl, onRssFeedUrlChange, tr("accounts.fields.firstFeedUrl"))
                                    Text(
                                        tr("accounts.setup.feedAccountHint"),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    if (rssFeedUrl.isNotBlank()) {
                                        FeedSettingsFields(feedSettings, !rssAccountAdding, collapsible = true) { feedSettings = it }
                                    }
                                    Button(
                                        onClick = { onAddRss(feedSettings.takeIf { rssFeedUrl.isNotBlank() }) },
                                        enabled = rssDisplayName.isNotBlank() && !rssAccountAdding,
                                        modifier = Modifier.fillMaxWidth(),
                                    ) {
                                        if (rssAccountAdding) {
                                            CircularProgressIndicator(
                                                modifier = Modifier.size(20.dp),
                                                strokeWidth = 2.dp,
                                                color = MaterialTheme.colorScheme.onPrimary,
                                            )
                                        } else {
                                            Text(tr("accounts.actions.saveAccount"))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AddAccountTabs(
    sections: List<AddAccountSection>,
    pagerState: PagerState,
) {
    val coroutineScope = rememberCoroutineScope()
    SecondaryTabRow(
        selectedTabIndex = pagerState.currentPage,
        modifier = Modifier.fillMaxWidth(),
        containerColor = MaterialTheme.colorScheme.background,
    ) {
        sections.forEachIndexed { index, section ->
            val (label, icon) =
                when (section) {
                    AddAccountSection.Mail -> tr("accounts.setup.mailTab") to Icons.Default.Email
                    AddAccountSection.Chat -> chatText("tab") to Icons.AutoMirrored.Filled.Chat
                    AddAccountSection.Rss -> tr("accounts.setup.rssTab") to Icons.Default.RssFeed
                }
            LeadingIconTab(
                selected = pagerState.currentPage == index,
                onClick = {
                    coroutineScope.launch {
                        pagerState.animateScrollToPage(index)
                    }
                },
                text = { Text(label, maxLines = 1) },
                icon = { Icon(icon, contentDescription = label) },
                selectedContentColor = MaterialTheme.colorScheme.onSurface,
                unselectedContentColor = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MailSecuritySelector(
    label: String,
    security: MailSecurity,
    onSecurityChange: (MailSecurity) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(label, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
            MailSecurity.entries.forEachIndexed { index, option ->
                SegmentedButton(
                    selected = option == security,
                    onClick = { onSecurityChange(option) },
                    shape = SegmentedButtonDefaults.itemShape(index, MailSecurity.entries.size),
                    icon = {},
                    label = {
                        Text(
                            when (option) {
                                MailSecurity.TLS -> "TLS"
                                MailSecurity.STARTTLS -> "STARTTLS"
                                MailSecurity.NONE -> tr("accounts.security.none")
                            },
                        )
                    },
                )
            }
        }
    }
}

@Composable
internal fun OAuthSignInButton(
    label: String,
    provider: String,
    onClick: () -> Unit,
) {
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surface,
        border = androidx.compose.foundation.BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        onClick = onClick,
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 18.dp, vertical = 13.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OAuthBrandIcon(provider = provider, size = 20.dp)
            Spacer(Modifier.width(12.dp))
            Text(label, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
        }
    }
}

@Composable
internal fun OAuthBrandIcon(
    provider: String,
    size: Dp,
) {
    if (provider == "outlook") {
        Column(Modifier.size(size), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(1.dp)) {
                Box(Modifier.weight(1f).fillMaxSize().background(Color(0xFFF25022)))
                Box(Modifier.weight(1f).fillMaxSize().background(Color(0xFF7FBA00)))
            }
            Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(1.dp)) {
                Box(Modifier.weight(1f).fillMaxSize().background(Color(0xFF00A4EF)))
                Box(Modifier.weight(1f).fillMaxSize().background(Color(0xFFFFB900)))
            }
        }
    } else {
        Image(
            painter = painterResource(Res.drawable.ic_google_g),
            contentDescription = null,
            modifier = Modifier.size(size),
        )
    }
}

/** "or" between two ways to the same result, on a rule across the page. */
@Composable
private fun OrDivider() {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        HorizontalDivider(Modifier.weight(1f), color = MaterialTheme.colorScheme.outlineVariant)
        Text(
            tr("accounts.setup.orDivider"),
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        HorizontalDivider(Modifier.weight(1f), color = MaterialTheme.colorScheme.outlineVariant)
    }
}

@Composable
internal fun SetupCard(
    title: String,
    content: @Composable ColumnScope.() -> Unit,
) {
    Card(Modifier.fillMaxWidth(), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            if (title.isNotBlank()) {
                Text(title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            }
            content()
        }
    }
}

@Composable
internal fun SetupField(
    value: String,
    onChange: (String) -> Unit,
    label: String,
    isPassword: Boolean = false,
    placeholder: String? = null,
    keyboardType: KeyboardType = KeyboardType.Unspecified,
    /** Keep what is typed as it is: iOS capitalizes and corrects it otherwise,
     *  a password that is shown too. */
    verbatim: Boolean = isPassword,
    onFocusLost: (() -> Unit)? = null,
    /** Not to be changed for now; it keeps the keyboard, as disabling doesn't. */
    readOnly: Boolean = false,
    /** Focus it as it appears. */
    autoFocus: Boolean = false,
    /** What the keyboard's action key does, if anything. */
    onSubmit: (() -> Unit)? = null,
) {
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (autoFocus) focus.requestFocus() }

    // Compose Multiplatform on iOS doesn't show the long-press paste menu while a
    // PasswordVisualTransformation is active, so reveal the password by default
    // there; the eye toggle still lets the user hide it. Android keeps it masked.
    var revealed by remember { mutableStateOf(isPassword && maskPasswordsByDefault.not()) }
    var wasFocused by remember { mutableStateOf(false) }

    // Use TextFieldState so that nativeTextKeyboardOptions (usingNativeTextInput
    // on iOS) actually takes effect – the value/onValueChange overload ignores it.
    val textFieldState = rememberTextFieldState(initialText = value)

    // What the parent was told, until it comes back as [value]: that can be a few
    // keys behind what was typed since, and must not undo them.
    val told = remember { mutableSetOf<String>() }

    // Sync external value → internal state (e.g. when the parent clears the form).
    LaunchedEffect(value) {
        val typed = textFieldState.text.toString()
        if (typed == value) {
            told.clear()
        } else if (value !in told) {
            told.clear()
            textFieldState.edit { replace(0, length, value) }
        }
    }

    // Propagate internal edits → external onChange callback.
    val latestValue by rememberUpdatedState(value)
    LaunchedEffect(textFieldState) {
        snapshotFlow { textFieldState.text.toString() }
            .collect { newText ->
                if (newText != latestValue) {
                    told += newText
                    onChange(newText)
                }
            }
    }

    OutlinedTextField(
        state = textFieldState,
        label = { Text(label) },
        placeholder = placeholder?.let { { Text(it) } },
        lineLimits = TextFieldLineLimits.SingleLine,
        readOnly = readOnly,
        onKeyboardAction = onSubmit?.let { submit -> KeyboardActionHandler { submit() } },
        keyboardOptions =
            nativeTextKeyboardOptions.copy(
                keyboardType = keyboardType,
                imeAction = if (onSubmit != null) ImeAction.Go else ImeAction.Unspecified,
                capitalization = if (verbatim) KeyboardCapitalization.None else KeyboardCapitalization.Unspecified,
                autoCorrectEnabled = if (verbatim) false else null,
            ),
        modifier =
            Modifier.fillMaxWidth().focusRequester(focus).let { m ->
                if (onFocusLost != null) {
                    m.onFocusChanged { focusState ->
                        if (wasFocused && !focusState.isFocused) onFocusLost()
                        wasFocused = focusState.isFocused
                    }
                } else {
                    m
                }
            },
        outputTransformation = if (isPassword && !revealed) PasswordOutputTransformation else null,
        trailingIcon =
            if (isPassword || value.isEmpty()) {
                {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        val clipboardManager = LocalClipboardManager.current
                        if (value.isEmpty()) {
                            IconButton(enabled = !readOnly, onClick = {
                                val text = clipboardManager.getText()?.text.orEmpty()
                                if (text.isNotEmpty()) {
                                    onChange(text)
                                }
                            }) {
                                Icon(
                                    Icons.Filled.ContentPaste,
                                    contentDescription = tr("common.paste"),
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        }
                        if (isPassword) {
                            IconButton(onClick = { revealed = !revealed }) {
                                Icon(
                                    if (revealed) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                                    contentDescription = tr(if (revealed) "accounts.actions.hidePassword" else "accounts.actions.showPassword"),
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        }
                    }
                }
            } else {
                null
            },
    )
}

/**
 * [OutputTransformation] that masks every character with a bullet (●),
 * equivalent to [PasswordVisualTransformation] but for the TextFieldState API.
 */
private object PasswordOutputTransformation : OutputTransformation {
    override fun TextFieldBuffer.transformOutput() {
        val masked = "●".repeat(length)
        replace(0, length, masked)
    }
}
