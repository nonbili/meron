package jp.nonbili.meron.shared

import jp.nonbili.meron.shared.protocol.ComposeDefaults
import jp.nonbili.meron.shared.protocol.DraftForwards
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class MobileResponseParsersTest {
    @Test
    fun recognizesTheCoreRefusingAnotherGoogleAccount() {
        assertTrue(
            isWrongGoogleAccountFailure(
                "Signed in to Google as other.user@example.com, not me@example.com: sign in with me@example.com to reconnect it.",
            ),
        )
        assertTrue(isWrongGoogleAccountFailure("Google did not say which account signed in: sign in with me@example.com again."))
        assertFalse(isWrongGoogleAccountFailure("oauth response missing refresh_token"))
        assertFalse(isWrongGoogleAccountFailure(null))
    }

    @Test
    fun readsTheSignedInAccountIdFromAnOAuthReply() {
        assertEquals(
            "bob@example.com",
            parseAccountResponseId("""{"id":1,"result":{"account":{"id":"bob@example.com","email":"bob@example.com"}}}"""),
        )
        assertNull(parseAccountResponseId("""{"id":1,"result":{}}"""))
        assertNull(parseAccountResponseId("not json"))
    }

    @Test
    fun parsesAScheduledMessageForTheReader() {
        val content =
            parseScheduledContent(
                """{"id":1,"result":{"attachments":[{"filename":"plan.pdf","mime":"application/pdf","size":2048}],"bcc":"","body":"See you","cc":"carol@example.com","from":"alice@example.com","html":"<p>See you</p>","subject":"Plan","to":"bob@example.com"}}""",
            )
        assertEquals("alice@example.com", content.from)
        assertEquals("bob@example.com", content.to)
        assertEquals("carol@example.com", content.cc)
        assertEquals("Plan", content.subject)
        assertEquals("See you", content.body)
        assertEquals("<p>See you</p>", content.html)
        assertEquals(listOf(ScheduledAttachment("plan.pdf", 2048)), content.attachments)
        assertEquals("", parseScheduledContent("""{"id":1,"result":{"body":"plain","html":null,"attachments":[]}}""").html)
    }

    @Test
    fun parsesSearchFieldsAndBuiltQuery() {
        val fields =
            parseSearchFieldsResponse(
                """{"id":1,"result":{"from":"Ann Lee","to":"","subject":"plan","tags":"work","words":"budget","after":"2026-01-02","before":"","unread":true,"starred":false,"has_attachment":true}}""",
            )
        assertEquals(
            SearchFields(
                from = "Ann Lee",
                subject = "plan",
                tags = "work",
                words = "budget",
                after = "2026-01-02",
                unread = true,
                hasAttachment = true,
            ),
            fields,
        )
        assertEquals(
            """{"from":"Ann Lee","to":"","subject":"plan","tags":"work","words":"budget","after":"2026-01-02","before":"","unread":true,"starred":false,"has_attachment":true}""",
            fields.toJson(),
        )
        assertEquals("from:a@b.c", parseSearchBuildResponse("""{"id":2,"result":{"query":"from:a@b.c"}}"""))
    }

    @Test
    fun parsesStarredPageAndAllocatedIdentity() {
        val page =
            parseStarredItemsPage(
                """{"items":[{"id":"item","thread_id":"thread","account_id":"acc","folder_id":"INBOX","subject":"Design"}],"next_cursor":"starred:opaque"}""",
            )
        assertEquals(listOf("item"), page.items.map { it.id })
        assertEquals("starred:opaque", page.nextCursor)
        assertEquals("meron-draft-id@example.com", parseAllocatedMessageId("""{"message_id":"meron-draft-id@example.com"}"""))
    }

    @Test
    fun parsesAuthoritativeFolderUnreadChanges() {
        val changes =
            parseFolderUnreadChanges(
                """{"folder_counts":[{"account_id":"one","folder_id":"INBOX","unread":3},{"account_id":"two","folder_id":"Archive","unread":0}]}""",
            )

        assertEquals(
            listOf(
                FolderUnreadChange("one", "INBOX", 3),
                FolderUnreadChange("two", "Archive", 0),
            ),
            changes,
        )
    }

    @Test
    fun parsesAccountListEnvelope() {
        val accounts =
            parseAccountListResponse(
                """{"id":1,"result":{"accounts":[{"id":"acc1","email":"me@example.com","display_name":"Me","needs_reconnect":false}]}}""",
            )

        assertEquals(1, accounts.size)
        assertEquals("acc1", accounts[0].id)
        assertEquals("me@example.com", accounts[0].email)
        assertEquals("Me", accounts[0].displayName)
        assertFalse(accounts[0].needsReconnect)
    }

    @Test
    fun detectsOAuthLoginFailureMessages() {
        assertTrue(
            isOAuthLoginFailure(
                """oauth login failed: no response: code: None, info: Some("[AUTHENTICATIONFAILED] Invalid credentials (Failure)")""",
            ),
        )
        assertTrue(isOAuthLoginFailure("smtp auth: permanent error (535): 5.7.8 Username and Password not accepted"))
        assertTrue(isOAuthLoginFailure("login failed: [AUTHENTICATIONFAILED] Invalid credentials"))
        assertFalse(isOAuthLoginFailure(null))
        assertFalse(isOAuthLoginFailure("smtp connect: connection refused"))
        assertFalse(isOAuthLoginFailure("account needs reconnect: me@gmail.com"))
    }

    @Test
    fun parsesStorageUsageEnvelope() {
        val usage =
            parseStorageUsageResponse(
                """{"id":40,"result":{"cacheBytes":1234,"dbBytes":5678}}""",
            )

        assertEquals(1234, usage.cacheBytes)
        assertEquals(5678, usage.dbBytes)
    }

    @Test
    fun discoveryKeepsDefaultPortsAndSkipsUnknownHints() {
        val settings = parseAutodiscoverResponse("""{"sign_in":"outlook","imap_host":"imap.example.com","imap_security":"future"}""")
        assertEquals("outlook", settings.signIn)
        assertEquals("imap.example.com", settings.imapHost)
        assertEquals("", settings.imapSecurity)
        assertEquals(993, settings.imapPort)
        assertEquals(465, settings.smtpPort)
    }

    @Test
    fun parsesAutodiscoverEnvelope() {
        val discovered =
            parseAutodiscoverResponse(
                """{"id":10,"result":{"imap_host":"imap.gmail.com","imap_port":993,"smtp_host":"smtp.gmail.com","smtp_port":465,"username":"me@gmail.com","provider_name":"Gmail","source":"known","app_password_hint":{"provider":"Gmail","url":"https://example.com/passwords"}}}""",
            )

        assertEquals("imap.gmail.com", discovered.imapHost)
        assertEquals(993, discovered.imapPort)
        assertEquals("smtp.gmail.com", discovered.smtpHost)
        assertEquals(465, discovered.smtpPort)
        assertEquals("me@gmail.com", discovered.username)
        assertEquals("Gmail", discovered.providerName)
        assertEquals("known", discovered.source)
        assertEquals("Gmail", discovered.appPasswordProvider)
        assertEquals("https://example.com/passwords", discovered.appPasswordUrl)
        assertEquals("", discovered.imapSecurity)

        val checked =
            parseAutodiscoverResponse(
                """{"imap_host":"mail.example.net","imap_port":1143,"imap_security":"starttls","smtp_host":"mail.example.net","smtp_port":465,"smtp_security":"tls","source":"srv"}""",
            )
        assertEquals("starttls", checked.imapSecurity)
        assertEquals("tls", checked.smtpSecurity)
    }

    @Test
    fun parsesFeedRetentionThatFollowsTheAccount() {
        val follows = parseRssFeedSettingsResponse("""{"title_allowlist":"","title_blocklist":"","fetch_full_article":false,"retention_limit":null}""")
        assertNull(follows.retentionLimit)
        assertEquals(0L, parseRssFeedSettingsResponse("""{"retention_limit":0}""").retentionLimit)
        assertEquals(3L, parseRetentionRemovedResponse("""{"ok":true,"limit":5,"removed":3}"""))
    }

    @Test
    fun parsesAccountPrefsAndAliases() {
        val accounts =
            parseAccountListResponse(
                """{"accounts":[{"id":"acc1","email":"me@example.com","display_name":"Me","sender_name":"Sender","avatar_url":"https://example.com/avatar.png","load_remote_images":true,"included_in_unified":false,"muted":true,"paused":true,"conversation_html":false,"rss_sync_interval_minutes":30,"rss_retention_limit":200,"chat_wallpaper":{"kind":"preset","presetId":"grid"},"color":"#3b82f6","aliases":[{"email":"alias@example.com","name":"Alias","send_via":"acc2"}]}]}""",
            )

        val account = accounts.single()
        assertEquals("Sender", account.senderName)
        assertEquals("https://example.com/avatar.png", account.avatarUrl)
        assertTrue(account.loadRemoteImages)
        assertFalse(account.includedInUnified)
        assertTrue(account.muted)
        assertTrue(account.paused)
        assertFalse(account.conversationHtml)
        assertEquals(30, account.rssSyncIntervalMinutes)
        assertEquals(200, account.rssRetentionLimit)
        assertEquals("alias@example.com", account.aliases.single().email)
        assertEquals("Alias", account.aliases.single().name)
        assertEquals("acc2", account.aliases.single().sendVia)
        assertEquals("preset", account.chatWallpaperKind)
        assertEquals("grid", account.chatWallpaperPresetId)
        assertEquals("#3b82f6", account.color)
    }

    @Test
    fun parsesAccountProxyAndFallsBackToTheAppProxy() {
        val proxied =
            parseAccountListResponse(
                """{"accounts":[{"id":"acc1","email":"me@example.com","proxy":{"mode":"socks5","host":"127.0.0.1","port":9050,"username":"u","password":"p"}}]}""",
            ).single()
        assertEquals("socks5", proxied.proxy.mode)
        assertEquals("127.0.0.1", proxied.proxy.host)
        assertEquals(9050, proxied.proxy.port)
        assertEquals("u", proxied.proxy.username)
        assertTrue(proxied.proxy.usable)

        // An account stored before proxy support carries no proxy object at all.
        val legacy =
            parseAccountListResponse(
                """{"accounts":[{"id":"acc1","email":"me@example.com"}]}""",
            ).single()
        assertEquals(ProxySpec.followApp, legacy.proxy)
    }

    @Test
    fun readsAccountFieldsFromTheTopLevelWhenNestedObjectsComeFirst() {
        // Accounts synced over WebDAV can list aliases and proxy before the account's own fields.
        val account =
            parseAccountListResponse(
                """{"accounts":[{"id":"acc1","aliases":[{"email":"alias@example.com","name":"Alias"}],"proxy":{"mode":"socks5","host":"127.0.0.1","port":9050,"username":"proxy-user"},"email":"main@example.com","username":"main-user"}]}""",
            ).single()
        assertEquals("main@example.com", account.email)
        assertEquals("main-user", account.username)
        assertEquals(listOf("alias@example.com"), account.aliases.map { it.email })
        assertEquals("proxy-user", account.proxy.username)
    }

    @Test
    fun parsesAppProxyResponse() {
        assertEquals(
            ProxySpec(mode = "http", host = "gateway.corp", port = 3128),
            parseProxyResponse("""{"proxy":{"mode":"http","host":"gateway.corp","port":3128}}"""),
        )
        // No row stored, and an explicit null, both mean "no proxy".
        assertEquals(ProxySpec.off, parseProxyResponse("""{"ok":true}"""))
        assertEquals(ProxySpec.off, parseProxyResponse("""{"proxy":null}"""))
        assertFalse(parseProxyResponse("""{"proxy":{"mode":"socks5","host":"h"}}""").usable)
    }

    @Test
    fun parsesThreadListEnvelope() {
        val threads =
            parseThreadListResponse(
                """{"id":2,"result":{"threads":[{"id":"acc#INBOX#t","account_id":"acc","folder_id":"INBOX","from_name":"Ada","subject":"Hello","preview":"Snippet","date":1700000000,"unread":true,"unread_count":2,"starred":true,"has_starred_items":true,"has_draft":true,"feed_url":"https://example.com/feed.xml"}],"folder_unread":3}}""",
            )

        assertEquals(1, threads.size)
        assertEquals("acc#INBOX#t", threads[0].id)
        assertEquals("acc", threads[0].accountId)
        assertEquals("INBOX", threads[0].folder)
        assertEquals("Ada", threads[0].sender)
        assertEquals("Hello", threads[0].subject)
        assertEquals("Snippet", threads[0].preview)
        assertEquals(1_700_000_000, threads[0].dateEpochSeconds)
        assertTrue(threads[0].unread)
        assertEquals(2, threads[0].unreadCount)
        assertTrue(threads[0].starred)
        assertTrue(threads[0].hasStarredItems)
        assertTrue(threads[0].hasDraft)
        assertEquals("https://example.com/feed.xml", threads[0].feedUrl)
    }

    @Test
    fun threadListSenderFallsBackToAddressWhenNameIsEmpty() {
        val threads =
            parseThreadListResponse(
                """{"result":{"threads":[{"id":"acc#INBOX#t","account_id":"acc","folder_id":"INBOX","from_name":"","from_addr":"ada@example.com","subject":"Hello"}]}}""",
            )

        assertEquals(1, threads.size)
        assertEquals("ada@example.com", threads[0].sender)
    }

    @Test
    fun threadListKeepsSenderAddressBesideDisplayName() {
        // The row shows the name; the sender image needs the address.
        val threads =
            parseThreadListResponse(
                """{"result":{"threads":[{"id":"acc#INBOX#t","account_id":"acc","folder_id":"INBOX","from_name":"Juno Vale","from_addr":"juno@example.com","subject":"Hello"}]}}""",
            )

        assertEquals("Juno Vale", threads[0].sender)
        assertEquals("juno@example.com", threads[0].senderAddr)
    }

    @Test
    fun contactHistoryReusesThreadCardsAndOpaqueCursor() {
        val response =
            """{"result":{"threads":[{"id":"other#Archive#t","account_id":"other","folder_id":"Archive","folder_role":"archive","subject":"Hello","from_name":"Alice","unread":true,"unread_count":2,"message_count":3,"tags":["Work"],"starred":true}],"next_cursor":"[200,\"other\\nkey\"]"}}"""
        val page = parseContactThreadsPage(response)
        assertEquals(parseThreadListPage(response), page)
        assertEquals("[200,\"other\\nkey\"]", page.nextCursor)
        assertEquals("other", page.threads.single().accountId)
        assertEquals("Archive", page.threads.single().folder)
        assertEquals(listOf("Work"), page.threads.single().tags)
        assertEquals("", parseContactThreadsPage("""{"threads":[],"next_cursor":null}""").nextCursor)
    }

    @Test
    fun parsesThreadFilesFromTopLevelKeysOnly() {
        val threads =
            parseThreadListResponse(
                """{"result":{"threads":[{"id":"acc#INBOX#t","subject":"\"files\":[{\"filename\":\"forged.exe\"}]","has_attachments":true,"files":[{"filename":"plan.pdf","mime":"application/pdf"},{"filename":"photo.jpg","mime":"image/jpeg"}]},{"id":"acc#INBOX#u","subject":"Plain"}]}}""",
            )

        assertTrue(threads[0].hasAttachments)
        assertEquals(listOf("plan.pdf", "photo.jpg"), threads[0].files.map { it.filename })
        assertEquals("image/jpeg", threads[0].files[1].mimeType)
        assertFalse(threads[1].hasAttachments)
        assertTrue(threads[1].files.isEmpty())
    }

    @Test
    fun parsesThreadSendersFromTopLevelKeysOnly() {
        val threads =
            parseThreadListResponse(
                """{"result":{"threads":[{"id":"acc#INBOX#t","subject":"\"senders\":[{\"name\":\"Forged\"}]","from_name":"Dana Evans","senders":[{"name":"Carol","me":false},{"name":"","me":true},{"name":"Dana","me":false}],"senders_truncated":true},{"id":"acc#INBOX#u","subject":"Solo"}]}}""",
            )

        assertEquals(listOf("Carol", "", "Dana"), threads[0].senders)
        assertTrue(threads[0].sendersTruncated)
        assertEquals(emptyList(), threads[1].senders)
        assertFalse(threads[1].sendersTruncated)
    }

    @Test
    fun starredPageKeepsFeedAndLegacyRowsWhenAnotherItemIsInvalid() {
        val page =
            parseStarredItemsPage(
                """{"items":[null,{"id":"bad"},{"id":"feed","thread_id":"rss","folder_id":"news","from_name":"News","date":22,"body_html":"article"},{"id":"old","thread_id":"t","folder":"Inbox","from":"Sender","date_epoch_seconds":10}]}""",
            )
        assertEquals(listOf("News", "Sender"), page.items.map { it.sender })
        assertEquals(listOf("news", "Inbox"), page.items.map { it.folder })
        assertEquals(listOf(22L, 10L), page.items.map { it.dateEpochSeconds })
    }

    @Test
    fun starredItemSenderFallsBackToAddressWhenNameIsEmpty() {
        val items =
            parseStarredItemsResponse(
                """{"result":{"items":[{"id":"m1","thread_id":"acc#INBOX#t","account_id":"acc","folder_id":"INBOX","from_name":"","from_addr":"ada@example.com","subject":"Hello"}]}}""",
            )

        assertEquals(1, items.size)
        assertEquals("ada@example.com", items[0].sender)
        assertEquals("ada@example.com", items[0].senderAddr)
    }

    @Test
    fun parsesThreadListNextCursor() {
        val page =
            parseThreadListPage(
                """{"id":2,"result":{"threads":[{"id":"acc#INBOX#t","account_id":"acc","folder_id":"INBOX","date":1700000000}],"next_cursor":"1700000000:1","folder_unread":7,"folder_synced":true}}""",
            )

        assertEquals(1, page.threads.size)
        assertEquals("1700000000:1", page.nextCursor)
        assertEquals(7, page.folderUnread)
        assertTrue(page.folderSynced == true)
        assertFalse(page.searchIncomplete)
    }

    @Test
    fun parsesIncompleteSearchFlag() {
        val page =
            parseThreadListPage(
                """{"id":2,"result":{"threads":[],"search_incomplete":true}}""",
            )

        assertTrue(page.searchIncomplete)
    }

    @Test
    fun dropsDuplicateThreadIdsInOnePage() {
        val page =
            parseThreadListPage(
                """{"id":2,"result":{"threads":[{"id":"acc#INBOX#t","subject":"first","date":1700000000},{"id":"acc#INBOX#t","subject":"dupe","date":1700000001},{"id":"acc#INBOX#u","date":1700000002}]}}""",
            )

        assertEquals(listOf("acc#INBOX#t", "acc#INBOX#u"), page.threads.map { it.id })
        assertEquals("first", page.threads[0].subject)
    }

    @Test
    fun dropsDuplicateStarredItemIds() {
        val items =
            parseStarredItemsResponse(
                """{"id":3,"result":{"items":[{"id":"m1","thread_id":"t1","subject":"first"},{"id":"m1","thread_id":"t1","subject":"dupe"},{"id":"m2","thread_id":"t1"}]}}""",
            )

        assertEquals(listOf("m1", "m2"), items.map { it.id })
        assertEquals("first", items[0].subject)
    }

    @Test
    fun dropsDuplicateMessageIdsInThreadPage() {
        val page =
            parseThreadReadPage(
                """{"id":4,"result":{"messages":[{"id":"m1","body":"first"},{"id":"m1","body":"dupe"},{"id":"m2","body":"other"}]}}""",
            )

        assertEquals(listOf("m1", "m2"), page.messages.map { it.id })
        assertEquals("first", page.messages[0].body)
    }

    @Test
    fun readsTheCoreReplyRecipientsForAThreadMessage() {
        val page =
            parseThreadReadPage(
                """{"id":5,"result":{"messages":[{"id":"m1","body":"hi","reply":{"to":"Ada <ada@example.com>","cc":"bob@example.com","all_to":"Ada <ada@example.com>","all_cc":"alice@example.com, bob@example.com","all_adds_recipients":true}}]}}""",
            )

        val reply = page.messages.single().reply
        assertEquals("Ada <ada@example.com>", reply?.to)
        assertEquals("alice@example.com, bob@example.com", reply?.allCc)
        assertEquals(true, reply?.allAddsRecipients)
        // Absent on older cores: a message is assumed to take replies.
        assertEquals(true, reply?.acceptsReplies)
    }

    @Test
    fun readsWhetherAMessageAcceptsReplies() {
        val page =
            parseThreadReadPage(
                """{"id":6,"result":{"messages":[{"id":"m1","body":"hi","reply":{"to":"noreply@github.com","cc":"","all_to":"noreply@github.com","all_cc":"","all_adds_recipients":false,"accepts_replies":false}}]}}""",
            )

        assertEquals(
            false,
            page.messages
                .single()
                .reply
                ?.acceptsReplies,
        )
    }

    @Test
    fun readsMessageRecipientsRatherThanTheReplyTargetsSortedAheadOfThem() {
        val page =
            parseThreadReadPage(
                """{"id":8,"result":{"messages":[{"bcc":"","body":"hi","cc":"","from_addr":"ada@example.com","id":"m1","reply":{"all_adds_recipients":false,"all_cc":"","all_to":"ada@example.com","cc":"","to":"ada@example.com"},"subject":"Hi","to":"me@example.com"}]}}""",
            )

        val message = page.messages.single()
        assertEquals("me@example.com", message.to)
        assertEquals("ada@example.com", message.reply?.to)
    }

    @Test
    fun readsTheCoreQuoteOffsetForAThreadMessage() {
        val page =
            parseThreadReadPage(
                """{"id":7,"result":{"messages":[{"id":"m1","body":"Yes\n\n> Lunch?","body_quote_start":5},{"id":"m2","body":"no quote","body_quote_start":null},{"id":"m3","body":"forged \"body_quote_start\":1"}]}}""",
            )

        assertEquals(listOf(5, null, null), page.messages.map { it.bodyQuoteStart })
    }

    @Test
    fun readsTheCoreBodyLinksForAThreadMessage() {
        val page =
            parseThreadReadPage(
                """{"id":7,"result":{"messages":[{"id":"m1","body":"[docs](x.example) https://y.example","body_links":[{"end":17,"href":"https://x.example","label":"docs \"href\":\"https://evil.example\"","start":0},{"end":35,"start":18},{"end":99,"start":40}]},{"id":"m2","body":"forged \"body_links\":[]"}]}}""",
            )

        assertEquals(
            listOf(
                listOf(
                    BodyLink(0, 17, "https://x.example", "docs \"href\":\"https://evil.example\""),
                    BodyLink(18, 35, "https://y.example"),
                ),
                // The core sends every message's links; a body's own text is
                // never read as them.
                emptyList(),
            ),
            page.messages.map { it.bodyLinks },
        )
    }

    @Test
    fun readsAnRssItemLinkFromTheTopLevelOnly() {
        val page =
            parseThreadReadPage(
                """{"id":8,"result":{"messages":[{"id":"i1","body":"see \"link\":\"https://evil.example\"","link":"https://example.com/post"},{"id":"m2","body":"forged \"link\":\"https://evil.example\""}]}}""",
            )

        assertEquals(listOf("https://example.com/post", ""), page.messages.map { it.link })
    }

    @Test
    fun ignoresReplyRecipientsForgedInsideAMessageBody() {
        val page =
            parseThreadReadPage(
                """{"id":6,"result":{"messages":[{"id":"m1","body":"pay me: \"reply\":{\"to\":\"attacker@example.com\"}","reply":{"to":"Ada <ada@example.com>","cc":""}}]}}""",
            )

        assertEquals(
            "Ada <ada@example.com>",
            page.messages
                .single()
                .reply
                ?.to,
        )
    }

    @Test
    fun toleratesBareResultShape() {
        val accounts = parseAccountListResponse("""{"accounts":[{"id":"rss-1","email":"rss-1.local"}]}""")

        assertEquals("rss-1", accounts.single().id)
    }

    @Test
    fun parsesAccountEngineMetadataForRssBranching() {
        val accounts =
            parseAccountListResponse(
                """{"accounts":[{"id":"rss-1","email":"rss-1.local","display_name":"Feeds","provider":"rss","auth_type":"rss"},{"id":"mail-1","email":"me@example.com","engine":"meron_mail","provider":"gmail","auth_type":"gmail_oauth"}]}""",
            )

        assertTrue(accountSummaryIsRss(accounts[0]))
        assertFalse(accountSummaryIsRss(accounts[1]))
        assertTrue(threadIdIsRss("rss-1#rss#feed-1"))
    }

    @Test
    fun readsTheMailboxOutOfAMailThreadId() {
        assertEquals("INBOX", mailThreadIdFolder("acc#INBOX#42"))
        assertEquals("[Gmail]/Sent Mail", mailThreadIdFolder("acc#[Gmail]/Sent Mail#t.a2V5"))
        // The key is a UID or base64, so a "#" past the first belongs to the
        // mailbox name — some servers really do have one.
        assertEquals("#shared/Team", mailThreadIdFolder("acc##shared/Team#t.a2V5"))
        // Ids that name no mailbox report none rather than guessing one.
        assertEquals("", mailThreadIdFolder("rss-1#rss#feed-1"))
        assertEquals("", mailThreadIdFolder("acc#INBOX"))
        assertEquals("", mailThreadIdFolder("#INBOX#k1"))
        assertEquals("", mailThreadIdFolder(""))
    }

    @Test
    fun parsesFolderListEnvelopeAndRssFolderShape() {
        val folders =
            parseFolderListResponse(
                """{"id":4,"result":{"folders":[{"id":"INBOX","account_id":"acc","name":"INBOX","unread":3,"delimiter":"."},{"id":"inbox","role":"inbox","unread":2},{"id":"Work","name":"Work","notify":true,"notify_live":true},{"id":"Quarantine","role":"junk","special_use":"junk"}]}}""",
            )

        assertEquals(4, folders.size)
        assertEquals(false, folders[0].notify)
        assertEquals(true, folders[2].notify)
        assertEquals(true, folders[2].notifyLive)
        assertEquals(false, folders[0].notifyLive)
        assertEquals("acc", folders[0].accountId)
        assertEquals("INBOX", folders[0].name)
        assertEquals(3, folders[0].unread)
        assertEquals(".", folders[0].delimiter)
        assertEquals("inbox", folders[1].name)
        assertEquals(2, folders[1].unread)
        assertEquals("", folders[1].delimiter)
        assertEquals(null, folders[2].specialUse)
        assertEquals("junk", folders[3].specialUse)
    }

    @Test
    fun parsesContactSuggestionsAndFormatsRecipients() {
        val contacts =
            parseContactSuggestResponse(
                """{"id":5,"result":{"contacts":[{"name":"Bea","addr":"bea@example.com"},{"name":"","addr":"aki@example.com"}]}}""",
            )

        assertEquals(2, contacts.size)
        assertEquals("Bea <bea@example.com>", formatContactSuggestion(contacts[0]))
        assertEquals("aki@example.com", formatContactSuggestion(contacts[1]))
        assertEquals("ada@example.com, Bea <bea@example.com>, ", replaceRecipientTail("ada@example.com, be", contacts[0]))
        assertEquals("be", recipientTail("ada@example.com, be"))
    }

    @Test
    fun quotesDisplayNamesWithRecipientSpecials() {
        assertEquals(
            "\"Doe, Jane\" <jane@example.com>",
            formatContactSuggestion(ContactSuggestion(name = "Doe, Jane", addr = "jane@example.com")),
        )
        assertEquals(
            "\"Ada \\\"Lovelace\\\"\" <ada@example.com>",
            formatContactSuggestion(ContactSuggestion(name = "Ada \"Lovelace\"", addr = "ada@example.com")),
        )
        // Plain names stay unquoted.
        assertEquals(
            "Bea <bea@example.com>",
            formatContactSuggestion(ContactSuggestion(name = "Bea", addr = "bea@example.com")),
        )
    }

    @Test
    fun recipientHelpersIgnoreCommasInQuotesAndBrackets() {
        val quoted = "\"Doe, Jane\" <jane@example.com>, be"
        assertEquals("be", recipientTail(quoted))
        assertEquals(
            listOf("\"Doe, Jane\" <jane@example.com>", " be"),
            splitRecipientEntries(quoted),
        )
        // A completed quoted-name entry is not split when the suggestion for
        // the tail is accepted.
        assertEquals(
            "\"Doe, Jane\" <jane@example.com>, Bea <bea@example.com>, ",
            replaceRecipientTail(quoted, ContactSuggestion(name = "Bea", addr = "bea@example.com")),
        )
        assertEquals(-1, lastRecipientSeparatorIndex("\"Doe, Jane\" <jane@example.com>"))
    }

    @Test
    fun normalizesSpreadsheetAndOutlookRecipients() {
        listOf("Bob <b@y.com", "\"Bob <b@y.com").forEach { malformed ->
            assertEquals(
                "$malformed\tc@z.com\td@w.com\t",
                normalizeRecipientInput("$malformed\tc@z.com\r\nd@w.com\r\n"),
            )
        }
        listOf(",", "; ", "\t", "\r\n", " ", "  ").forEach { separator ->
            assertEquals("a@x.com, b@y.com", normalizeRecipientInput("a@x.com${separator}b@y.com"))
        }
        assertEquals(
            "a@x.com, b@y.com, c@z.com, d@z.com, ",
            normalizeRecipientInput("a@x.com\tb@y.com\r\nc@z.com\td@z.com\r\n"),
        )
        assertEquals(
            "Alice Smith <a@x.com>, \"Doe, Jane\" <b@y.com>",
            normalizeRecipientInput("Alice Smith <a@x.com>; \"Doe, Jane\" <b@y.com>"),
        )
        assertEquals("Email, a@x.com, invalid", normalizeRecipientInput("Email\na@x.com\tinvalid"))
        assertEquals("\"Doe,", normalizeRecipientInput("\"Doe,"))
        assertEquals("a@x.com, ", normalizeRecipientInput("a@x.com "))
        assertEquals(
            "\"A \\\" B\" <a@x.com>, b@y.com",
            normalizeRecipientInput("\"A \\\" B\" <a@x.com>; b@y.com"),
        )
    }

    @Test
    fun rulesKeepOnlyTheAddressesOfNamedRecipients() {
        assertEquals("ann@client.example", ruleAddresses("Lee, Ann <ann@client.example>"))
        assertEquals("ann@client.example, ", ruleAddresses("\"Lee, Ann\" <ann@client.example>, "))
        assertEquals(
            "bob@client.example, ann@client.example, cy@client.example",
            ruleAddresses("bob@client.example, Lee, Ann <ann@client.example>, Cy <cy@client.example>"),
        )
        assertEquals("ann@client.example, acme ", ruleAddresses("Ann <ann@client.example>, acme "))
        listOf("", "Lee, Ann", "Lee, Ann <ann@cl", "Acme, ann@client.example, ", "@client.example").forEach {
            assertEquals(it, ruleAddresses(it))
        }
    }

    @Test
    fun malformedRecipientBoundariesSurviveChipRebuilding() {
        val completed = listOf("\"Bob <b@y.com", "c@z.com")
        val typing = joinRecipientEntries(completed + "d@w.comx")
        assertEquals(completed + "d@w.comx", splitRecipientEntries(typing))
        val blurred = joinRecipientEntries(completed + "d@w.com" + "")
        assertEquals(completed + "d@w.com" + "", splitRecipientEntries(blurred))
        val deleted = joinRecipientEntries(completed.take(1) + "d@w.com")
        assertEquals(listOf("\"Bob <b@y.com", "d@w.com"), splitRecipientEntries(deleted))
        assertEquals(
            "\"Bob <b@y.com\tc@z.com\tBea <bea@example.com>\t",
            replaceRecipientTail(typing, ContactSuggestion(name = "Bea", addr = "bea@example.com")),
        )
    }

    @Test
    fun buildsSendIdentitiesAndDetectsReplyAlias() {
        val account =
            AccountSummary(
                id = "acc1",
                email = "me@example.com",
                senderName = "Me",
                aliases = listOf(AccountAlias(email = "alias@example.com")),
            )
        val identities = accountSendIdentities(account)

        assertEquals(2, identities.size)
        assertEquals("Me <me@example.com>", formatSendIdentity(identities[0]))
        assertEquals("Me <alias@example.com>", formatSendIdentity(identities[1]))
        assertEquals(
            "alias@example.com",
            detectReplyFromIdentity(
                MessageBody(
                    id = "m1",
                    from = "Ada",
                    to = "Alias <alias@example.com>",
                    cc = "",
                    subject = "Hello",
                    body = "Body",
                ),
                account,
            ),
        )
        assertEquals(
            "",
            detectReplyFromIdentity(
                MessageBody(
                    id = "m2",
                    from = "Ada",
                    to = "Me <me@example.com>",
                    cc = "",
                    subject = "Hello",
                    body = "Body",
                ),
                account,
            ),
        )
        assertEquals(
            "alias@example.com",
            detectReplyFromIdentity(
                MessageBody(
                    id = "m3",
                    from = "Ada",
                    to = "Team <team@example.com>",
                    cc = "Alias <alias@example.com>",
                    subject = "Hello",
                    body = "Body",
                ),
                account,
            ),
        )
    }

    @Test
    fun detectsReplyIdentityByDomainWhenUnambiguous() {
        val account =
            AccountSummary(
                id = "acc",
                email = "alex@personal.example",
                aliases =
                    listOf(
                        AccountAlias(email = "alex@other.example"),
                        AccountAlias(email = "dev@personal.example"),
                        AccountAlias(email = "alex@work.example"),
                    ),
            )
        val cases =
            listOf(
                Triple("dev@work.example", "", "alex@work.example"),
                Triple("\"Dev, Team\" <DEV@WORK.EXAMPLE>", "", "alex@work.example"),
                Triple("other@elsewhere.test", "dev@work.example", "alex@work.example"),
                Triple("dev@work.example", "dev@personal.example", "dev@personal.example"),
                Triple("dev@work.example", "alex@personal.example", ""),
                Triple("unknown@personal.example", "", ""),
                Triple("dev@work.example, unknown@personal.example", "", ""),
                Triple("dev@elsewhere.test", "", ""),
                Triple("dev@mail.work.example", "", ""),
                Triple("", "", ""),
            )
        for ((to, cc, expected) in cases) {
            val message = MessageBody(id = "m", from = "Sender", to = to, cc = cc, subject = "Hello", body = "Body")
            assertEquals(expected, detectReplyFromIdentity(message, account), "To: $to; Cc: $cc")
        }
        val duplicateIdentity = account.copy(aliases = account.aliases + AccountAlias(email = "ALEX@WORK.EXAMPLE"))
        val message = MessageBody(id = "m", from = "Sender", to = "dev@work.example", cc = "", subject = "Hello", body = "Body")
        assertEquals("alex@work.example", detectReplyFromIdentity(message, duplicateIdentity))
    }

    @Test
    fun detectsEditAsNewIdentityFromTheOriginalSender() {
        val account =
            AccountSummary(
                id = "acc",
                email = "me@example.com",
                senderName = "Me",
                aliases = listOf(AccountAlias(email = "alias@example.com")),
            )

        fun sentFrom(addr: String) = MessageBody(id = "m", from = "Me", fromAddr = addr, to = "", cc = "", subject = "", body = "")

        assertEquals("alias@example.com", detectSenderFromIdentity(sentFrom("Alias@Example.com"), account))
        assertEquals("", detectSenderFromIdentity(sentFrom("me@example.com"), account))
        assertEquals("", detectSenderFromIdentity(sentFrom("ada@example.com"), account))
    }

    @Test
    fun usesTheDefaultFromWhenNoAddressOfTheAccountIsNamed() {
        val account =
            AccountSummary(
                id = "acc",
                email = "me@example.com",
                aliases = listOf(AccountAlias(email = "sales@example.com"), AccountAlias(email = "hello@other.example")),
                composeDefaults = ComposeDefaults(from = "HELLO@other.example"),
            )

        fun message(
            to: String,
            from: String = "ada@elsewhere.test",
        ) = MessageBody(id = "m", from = "", fromAddr = from, to = to, cc = "", subject = "", body = "")

        assertEquals("hello@other.example", defaultSenderFrom(account))
        assertEquals("hello@other.example", detectReplyFromIdentity(message(to = "list@elsewhere.test"), account))
        assertEquals("hello@other.example", detectSenderFromIdentity(message(to = ""), account))
        // An address written to, or from, is kept, the primary too.
        assertEquals("sales@example.com", detectReplyFromIdentity(message(to = "sales@example.com"), account))
        assertEquals("", detectReplyFromIdentity(message(to = "me@example.com"), account))
        assertEquals("", detectSenderFromIdentity(message(to = "", from = "me@example.com"), account))
        // An alias since removed is not sent from.
        assertEquals("", defaultSenderFrom(account.copy(aliases = emptyList())))
    }

    @Test
    fun parsesThreadReadEnvelope() {
        val messages =
            parseThreadReadResponse(
                """{"id":3,"result":{"messages":[{"id":"acc#INBOX#t#9","from_name":"Ada","from_addr":"ada@example.com","to":"Me <me@example.com>","cc":"Copy <copy@example.com>","bcc":"Hidden <hidden@example.com>","subject":"Cached subject","body":"Hello from cache","body_html":"<p>Hello from cache</p>","media_missing":2,"reactions":[{"emoji":"👍","from_name":"Bob","from_addr":"bob@example.com","outgoing":false}],"can_react":true,"forwarded":true,"draft_forwards":{"message_id":"original@example.com","account":"acc"},"date":300,"unread":true,"starred":true,"reply_to":"Team <team@example.com>","message_id":"m1@example.com","in_reply_to":"parent@example.com","references":"<root@example.com>","outgoing":true,"has_attachments":true,"attachments":[{"filename":"note.txt","mime":"text/plain","size":2,"key":"acc/INBOX/9/1.txt"},{"filename":"remote.jpg","mime":"image/jpeg","size":0,"url":"https://example.com/remote.jpg"}]}]}}""",
            )

        assertEquals(1, messages.size)
        assertEquals("acc#INBOX#t#9", messages[0].id)
        assertEquals("Ada", messages[0].from)
        assertEquals("Me <me@example.com>", messages[0].to)
        assertEquals("Copy <copy@example.com>", messages[0].cc)
        assertEquals("Hidden <hidden@example.com>", messages[0].bcc)
        assertEquals("Cached subject", messages[0].subject)
        assertEquals("Hello from cache", messages[0].body)
        assertEquals("<p>Hello from cache</p>", messages[0].bodyHtml)
        assertEquals(2, messages[0].mediaMissing)
        assertEquals("👍", messages[0].reactions.single().emoji)
        assertTrue(messages[0].canReact)
        assertTrue(messages[0].forwarded)
        assertEquals(DraftForwards("original@example.com", "acc"), messages[0].draftForwards)
        assertEquals("Bob", messages[0].reactions.single().fromName)
        assertEquals(300, messages[0].dateEpochSeconds)
        assertEquals("ada@example.com", messages[0].fromAddr)
        assertEquals("Team <team@example.com>", messages[0].replyTo)
        assertEquals("m1@example.com", messages[0].messageId)
        assertEquals("parent@example.com", messages[0].inReplyTo)
        assertEquals("<root@example.com>", messages[0].references)
        assertTrue(messages[0].unread)
        assertTrue(messages[0].outgoing)
        assertTrue(messages[0].starred)
        assertTrue(messages[0].hasAttachments)
        assertEquals(2, messages[0].attachments.size)
        assertEquals("note.txt", messages[0].attachments[0].filename)
        assertEquals("text/plain", messages[0].attachments[0].mimeType)
        assertEquals(2, messages[0].attachments[0].sizeBytes)
        assertEquals("acc/INBOX/9/1.txt", messages[0].attachments[0].key)
        assertEquals("https://example.com/remote.jpg", messages[0].attachments[1].url)
    }

    @Test
    fun parsesThreadReadNextCursor() {
        val page =
            parseThreadReadPage(
                """{"id":3,"result":{"messages":[{"id":"acc#INBOX#t#8","date":200}],"next_cursor":"uid:8"}}""",
            )

        assertEquals(1, page.messages.size)
        assertEquals("uid:8", page.nextCursor)
    }

    @Test
    fun parsesMediaFileUrlResponse() {
        assertEquals(
            "/media/avatars/acc/avatar.png",
            parseMediaFileUrlResponse("""{"url":"/media/avatars/acc/avatar.png"}"""),
        )
        assertEquals("", parseMediaFileUrlResponse("""{}"""))
        assertEquals("SGk=", parseAttachmentDataResponse("""{"data":"SGk="}"""))
    }

    @Test
    fun parsesMessageFolderIdSoDeletesTargetTheRightFolder() {
        // A thread can span folders; each message carries its own folder_id, which
        // delete/move must use instead of the thread's nominal folder.
        val page =
            parseThreadReadPage(
                """{"messages":[{"id":"acc#INBOX#t#7","folder_id":"INBOX"},{"id":"acc#INBOX#t#17","folder_id":"sent"}]}""",
            )

        assertEquals(2, page.messages.size)
        assertEquals("INBOX", page.messages[0].folderId)
        assertEquals("sent", page.messages[1].folderId)
    }

    @Test
    fun keepsEqualImapUidsFromDifferentFolders() {
        val page =
            parseThreadReadPage(
                """{"messages":[{"id":"acc#Sent#7","folder_id":"Sent","body":"outgoing"},{"id":"acc#INBOX#7","folder_id":"INBOX","body":"reply"}]}""",
            )

        assertEquals(2, page.messages.size)
        assertEquals(listOf("outgoing", "reply"), page.messages.map { it.body })
    }

    @Test
    fun detectsCoreErrorEnvelope() {
        assertEquals(
            "UID COPY: no response",
            coreErrorMessage("""{"error":{"message":"UID COPY: no response"},"id":1}"""),
        )
        // Success payloads have no top-level error object.
        assertNull(coreErrorMessage("""{"ok":true,"deleted":1,"trash":"trash"}"""))
        assertNull(coreErrorMessage("""{"result":{"error":{"message":"not an envelope"}}}"""))
        assertNull(coreErrorMessage("""{"result":{"defaults":"${"x".repeat(100_000)}"}}"""))
        assertEquals("line\n\"quoted\"", coreErrorMessage("""{"error":{"message":"line\n\"quoted\""}}"""))
    }

    @Test
    fun parseFeedRenameResponseReadsTheListedName() {
        assertEquals("Reuters: World News", parseFeedRenameResponse("""{"ok":true,"title":"Reuters: World News"}"""))
        assertEquals("", parseFeedRenameResponse("""{"ok":true}"""))
    }

    @Test
    fun parsesANewerStoreOrNone() {
        assertEquals(
            NewerSchema(found = 40, supported = 34),
            parseNewerSchemaResponse("""{"id":1,"result":{"newerSchema":{"found":40,"supported":34}}}"""),
        )
        assertNull(parseNewerSchemaResponse("""{"id":1,"result":{"newerSchema":null}}"""))
        assertNull(parseNewerSchemaResponse("""{"newerSchema":null}"""))
    }

    @Test
    fun requireCoreOkThrowsOnErrorAndPassesThroughSuccess() {
        val success = """{"ok":true,"deleted":1}"""
        assertEquals(success, requireCoreOk(success))

        val failure =
            assertFailsWith<RuntimeException> {
                requireCoreOk("""{"error":{"message":"Trash folder not found"}}""")
            }
        assertEquals("Trash folder not found", failure.message)
    }

    @Test
    fun parsesSyncNewMessagesDetail() {
        val detail = """{"account":"a1","folder":"INBOX","count":1,"messages":[{"uid":7,"subject":"Hi"}]}"""
        assertEquals(
            detail,
            parseSyncNewMessages("""{"id":1,"result":{"ok":true,"synced":1,"new_messages":$detail}}"""),
        )
        assertNull(parseSyncNewMessages("""{"id":1,"result":{"ok":true,"synced":0}}"""))
    }

    @Test
    fun parsesPartialFolderDeleteResult() {
        val result =
            parseFolderDeleteResponse(
                """{"result":{"ok":false,"removed":["Work/Reports"],"warning":"DELETE Work failed"}}""",
            )

        assertEquals(setOf("Work/Reports"), result.removed)
        assertEquals("DELETE Work failed", result.warning)
    }

    @Test
    fun parsesFolderRenamePairs() {
        val renamed =
            parseFolderRenameResponse(
                """{"result":{"ok":true,"renamed":[["Work","Jobs"],["Work/Reports","Jobs/Reports"]],"folders":[]}}""",
            )

        assertEquals(mapOf("Work" to "Jobs", "Work/Reports" to "Jobs/Reports"), renamed)
    }

    @Test
    fun parsesThreadActionLocationFromArchiveResponse() {
        val location =
            parseThreadActionLocationResponse(
                """{"ok":true,"moved":1,"folder":"Archive","thread_id":"acc#Archive#t.MQ"}""",
            )

        assertEquals("acc#Archive#t.MQ", location.threadId)
        assertEquals("Archive", location.folder)
        assertFalse(location.permanent)
    }

    @Test
    fun parsesAlreadyArchivedFromArchiveResponse() {
        val location =
            parseThreadActionLocationResponse(
                """{"already_archived":true,"folder":"Archive","moved":0,"ok":true,"thread_id":"acc#Archive#7"}""",
            )

        assertTrue(location.alreadyArchived)
        assertEquals("acc#Archive#7", location.threadId)
        assertEquals(
            "INBOX",
            parseThreadActionLocationResponse(
                """{"change":{"source_folder":"Other"},"moved":1,"ok":true,"source_folder":"INBOX"}""",
            ).sourceFolder,
        )
        assertFalse(parseThreadActionLocationResponse("""{"ok":true,"moved":1}""").alreadyArchived)
    }

    @Test
    fun threadActionLocationUsesTopLevelFieldsWhenChangeComesFirst() {
        val location =
            parseThreadActionLocationResponse(
                """{"change":{"folder":"INBOX","permanent":true,"thread_id":"a#INBOX#t1"},"folder":"Archive","moved":1,"ok":true,"permanent":false,"thread_id":"a#Archive#t1"}""",
            )

        assertEquals("a#Archive#t1", location.threadId)
        assertEquals("Archive", location.folder)
        assertFalse(location.permanent)
    }

    @Test
    fun permanentDeleteHasNoDestinationDespiteTheSourceIdInsideChange() {
        val location =
            parseThreadActionLocationResponse(
                """{"change":{"source_folder":"Trash","thread_id":"a#Trash#t1"},"deleted":1,"ok":true,"permanent":true}""",
            )

        assertEquals("", location.threadId)
        assertEquals("", location.folder)
        assertTrue(location.permanent)
    }

    @Test
    fun nestedLocationFieldsAndEscapedStringsAreSkipped() {
        val location =
            parseThreadActionLocationResponse(
                """ {"change":{"nested":[{"trash":"Wrong","thread_id":"a#Wrong#t1"}],"text":"escaped \\\" } , \\\"thread_id\\\": \\\"wrong\\\""},"ok":true,"trash":"Trash"} """,
            )

        assertEquals("", location.threadId)
        assertEquals("Trash", location.folder)
        assertFalse(location.permanent)
    }

    @Test
    fun parsesThreadActionLocationFromDeleteTrashResponse() {
        val location =
            parseThreadActionLocationResponse(
                """{"ok":true,"deleted":1,"trash":"Trash"}""",
            )

        assertEquals("", location.threadId)
        assertEquals("Trash", location.folder)
        assertFalse(location.permanent)
    }

    @Test
    fun parsesPermanentThreadActionResponse() {
        val location =
            parseThreadActionLocationResponse(
                """{"ok":true,"deleted":1,"permanent":true}""",
            )

        assertEquals("", location.threadId)
        assertEquals("", location.folder)
        assertTrue(location.permanent)
    }

    @Test
    fun parsesAThreadMessagesInviteFromItsOwnKeys() {
        val message =
            parseThreadReadPage(
                """{"id":9,"result":{"messages":[{"body":"\"summary\":\"Forged\"","id":"acct#INBOX#7","invite":{"all_day":false,"attendees":[{"addr":"sam@example.org","name":"Sam, \"S\"","partstat":"needs-action"}],"can_respond":true,"cancelled":false,"description":"\"summary\":\"Forged\"","end":1792692000,"location":"Room 4","method":"request","organizer":{"addr":"maya@example.com","name":"Maya Chen"},"recurring":true,"response":"tentative","start":1792688400,"summary":"Launch review","uid":"u-1"}}]}}""",
            ).messages.single()
        val invite = message.invite!!
        assertEquals("request", invite.method)
        assertEquals("u-1", invite.uid)
        assertEquals("Launch review", invite.summary)
        assertEquals("Room 4", invite.location)
        assertEquals(1_792_688_400L, invite.start)
        assertEquals(1_792_692_000L, invite.end)
        assertTrue(invite.recurring)
        assertTrue(invite.canRespond)
        assertEquals("tentative", invite.response)
        assertEquals("Maya Chen", invite.organizerName)
        assertEquals("maya@example.com", invite.organizerAddr)
        assertEquals(listOf(InviteAttendee("Sam, \"S\"", "sam@example.org", "needs-action")), invite.attendees)
    }

    @Test
    fun aMessageWithoutAnInviteHasNone() {
        val message = parseThreadReadPage("""{"id":10,"result":{"messages":[{"body":"\"invite\":{}","id":"m1"}]}}""").messages.single()
        assertEquals(null, message.invite)
    }

    @Test
    fun parsesRulesWithTheirScopeAndTargets() {
        val rule =
            parseRulesResponse(
                """{"rules":[{"id":"r","name":"Say \"hi\"","conditions":[{"field":"from","value":"a, b","negate":false},{"field":"subject","value":"say \"hi\"","negate":true}],"match_any":true,"tags":[],"mark_read":false,"star":true,"move_to":"folder","folder":"Saved","folder_account":"b","accounts":["a","b"],"copy_folder":"Kept","copy_account":"c","forward_to":"dan@example.org, eve@example.org","disabled":true,"sent":true}]}""",
            ).single()
        assertEquals(
            listOf(RuleCondition("from", "a, b"), RuleCondition("subject", "say \"hi\"", negate = true)),
            rule.conditions,
        )
        assertEquals("Say \"hi\"", rule.name)
        assertEquals(true, rule.matchAny)
        assertEquals("b", rule.folderAccount)
        assertEquals(listOf("a", "b"), rule.accounts)
        assertEquals("Kept", rule.copyFolder)
        assertEquals("c", rule.copyAccount)
        assertEquals("dan@example.org, eve@example.org", rule.forwardTo)
        assertEquals(true, rule.disabled)
        assertEquals(true, rule.sent)
        assertEquals(rule, parseRulesResponse("""{"rules":[${rule.toJson()}]}""").single())
        // Rules saved before there were any for sent mail are for received mail.
        assertEquals(false, parseRulesResponse("""{"rules":[{"id":"old","query":"","star":true}]}""").single().sent)
    }

    @Test
    fun parsesRulesAndStatusInsideNativeProtocolEnvelope() {
        val rule = Rule(id = "saved", conditions = listOf(RuleCondition("from", "sender@example.com")), star = true)
        val result = """{"rules":[${rule.toJson()}]}"""
        assertEquals(listOf(rule), parseRulesResponse("""{"id":1,"result":$result}"""))
        assertEquals(emptyList(), parseRulesResponse("""{"id":1,"result":{"rules":[]}}"""))
        val status = """{"log":[{"at":5,"rule_id":"saved","subject":"Invoice"}],"running":{"saved":40}}"""
        assertEquals(parseRuleStatusResponse(status), parseRuleStatusResponse("""{"id":1,"result":$status}"""))
    }

    @Test
    fun ruleRepliesKeepConflictsConditionOptionsAndLogDefaults() {
        val response = """{"result":{"conflict":true,"rules":[{"conditions":[{"field":"body","regex":true,"ignore_accents":true,"skip_quoted":true}]}]}}"""
        assertTrue(rulesSaveConflicted(response))
        val condition = parseRulesResponse(response).single().conditions.single()
        assertTrue(condition.regex && condition.ignoreAccents && condition.skipQuoted)
        assertEquals(1, parseRuleStatusResponse("""{"log":[{"rule_id":"r"}]}""").log.single().count)
        assertEquals(0, parseRuleStatusResponse("""{"log":[{"rule_id":"r","count":0}]}""").log.single().count)
        assertFailsWith<IllegalArgumentException> { parseRulesResponse("""{"rules":[{},42]}""") }
    }

    @Test
    fun ruleTimingDefaultsAndRoundTrips() {
        val old = parseRulesResponse("""{"rules":[{"id":"old","query":"","star":true}]}""").single()
        assertEquals("arrival", old.trigger)
        assertEquals(0L, old.delaySeconds)
        val timed = old.copy(trigger = "read", delaySeconds = 300)
        assertEquals(timed, parseRulesResponse("""{"rules":[${timed.toJson()}]}""").single())
    }

    @Test
    fun parsesWhatARunOfARuleWouldSkip() {
        assertEquals(RuleMatches(count = 3, withoutBody = 2), parseRuleMatchesResponse("""{"count":3,"without_body":2}"""))
        assertEquals(RuleMatches(count = 3), parseRuleMatchesResponse("""{"id":1,"result":{"count":3}}"""))
        assertEquals(true, RuleCondition("subject_or_body", "x").readsBody)
        assertEquals(false, RuleCondition("subject", "x").readsBody)
        val participant = RuleCondition("participant", "x")
        assertTrue(participant.readsAddresses && participant.readsText && participant.valued)
        assertEquals(false, RuleCondition("subject", "x").readsAddresses)
    }

    @Test
    fun parsesRuleStatus() {
        val status =
            parseRuleStatusResponse(
                """{"log":[{"at":5,"rule_id":"r","account":"a","subject":"Invoice","count":1,"failed":true,"detail":"gone"}],"running":{"r":40}}""",
            )
        assertEquals(RuleLogEntry(at = 5, ruleId = "r", subject = "Invoice", failed = true, detail = "gone"), status.log.single())
        assertEquals(mapOf("r" to 40), status.running)
        assertEquals(RuleStatus(), parseRuleStatusResponse("""{"log":[],"running":{}}"""))
    }

    @Test
    fun parsesCalendarItemsAndTheirRestorePayload() {
        val items =
            parseCalendarEventsResponse(
                """{"events":[{"account":"","all_day":true,"end":1790899200,"id":"task-1","key":"task:task-1","list_id":"l1","notes":"\"id\":\"forged\"","recurring":false,"repeat":"","response":"","source":"task","start":1790812800,"thread_id":"","title":"File report"},{"account":"acct","all_day":false,"end":1790816400,"id":"event-1","key":"event-1@1790812800","location":"Room 4","recurring":true,"repeat":"","response":"tentative","source":"invite","start":1790812800,"thread_id":"acct#INBOX#t.x","title":"Review","invite_occurrence":true},{"title":"no id"}]}""",
            )
        assertEquals(2, items.size)
        assertEquals(CalendarItem(id = "task-1", key = "task:task-1", source = "task", title = "File report", notes = "\"id\":\"forged\"", start = 1_790_812_800, end = 1_790_899_200, allDay = true, listId = "l1"), items[0])
        assertEquals("invite", items[1].source)
        assertEquals("tentative", items[1].response)
        assertEquals("acct#INBOX#t.x", items[1].threadId)
        assertTrue(items[1].recurring)
        assertTrue(items[1].inviteOccurrence)
        assertFalse(items[0].inviteOccurrence)
        assertEquals("""{"id":"event-1"}""", parseCalendarRestorePayload("""{"ok":true,"restore":{"id":"event-1"}}"""))
        assertEquals(null, parseCalendarRestorePayload("""{"ok":true,"restore":null}"""))
    }

    @Test
    fun parsesAnEventsDetailsAndItsPeople() {
        val details =
            parseEventDetailsResponse(
                """{"event":{"id":"e","source":"invite","repeat":"daily"},"organizer":{"name":"Maya","addr":"maya@example.com"},"attendees":[{"name":"","addr":"ben@example.com","partstat":"accepted"}]}""",
            )
        assertEquals("daily", details?.event?.repeat)
        assertEquals("Maya", details?.organizer?.name)
        assertEquals(listOf("ben@example.com" to "accepted"), details?.attendees?.map { it.addr to it.partstat })
        assertEquals(null, parseEventDetailsResponse("""{"event":null}"""))
        assertEquals(1_790_812_800, parseCalendarEventsResponse("""{"events":[{"id":"e","source":"event","occurrence":1790812800}]}""")[0].occurrence)
    }

    @Test
    fun calendarAlertsDistinguishDefaultNoneAndOwn() {
        val items =
            parseCalendarEventsResponse(
                """{"events":[{"id":"a","source":"event","alerts":null},{"id":"b","source":"event","alerts":[]},{"id":"c","source":"event","alerts":[60, 5]}]}""",
            )
        assertEquals(listOf(null, emptyList(), listOf(60, 5)), items.map { it.alerts })
        val params = CalendarEventParams(title = "", start = 1, end = 2)
        assertTrue(params.toJson().contains(""""alerts":null"""))
        assertTrue(params.copy(alerts = listOf(30)).toJson().contains(""""alerts":[30]"""))
    }

    @Test
    fun theRssAllFeedsCardTakesTheAppsName() {
        val threads =
            parseThreadListPage(
                """{"threads":[
                    {"id":"rss-a#rss#all","thread_id":"rss-a#rss#all","account_id":"rss-a","from_name":"All","subject":"All","all_feeds":true},
                    {"id":"rss-a#rss#feed-1","thread_id":"rss-a#rss#feed-1","account_id":"rss-a","from_name":"Feed","subject":"Feed","feed_url":"https://example.com/feed"}
                ]}""",
            ).threads
        assertTrue(threads[0].allFeeds)
        assertFalse(threads[1].allFeeds)
        assertTrue(threadIdIsAllFeeds(threads[0].id))
        assertFalse(threadIdIsAllFeeds(threads[1].id))
        // A folder's "All" card, but not an item of it.
        assertTrue(threadIdIsAllFeeds("rss-a#rss#all.TmV3cw"))
        assertFalse(threadIdIsAllFeeds("rss-a#rss#all.TmV3cw#feed-1#item"))

        val labelled = threads.withAllFeedsLabel("All feeds")
        assertEquals("All feeds", labelled[0].sender)
        assertEquals("All feeds", labelled[0].subject)
        assertEquals(threads[1], labelled[1])
        val feeds = threads.drop(1)
        assertTrue(feeds.withAllFeedsLabel("All feeds") === feeds)
    }
}
