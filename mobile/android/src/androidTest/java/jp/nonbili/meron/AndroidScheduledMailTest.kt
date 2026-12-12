package jp.nonbili.meron

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkInfo
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.await
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.net.InetAddress
import java.net.ServerSocket
import java.util.UUID
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

@RunWith(AndroidJUnit4::class)
class AndroidScheduledMailTest {
    @Test
    fun replanningTheSameDeadlineReplacesRunningWorkAndPrunesObsoleteJobs() =
        runBlocking {
            val context = ApplicationProvider.getApplicationContext<MeronApplication>()
            val manager = WorkManager.getInstance(context)
            val deadline = System.currentTimeMillis() / 1000 + 60
            val currentWorkId = UUID.randomUUID()
            val finishing =
                OneTimeWorkRequestBuilder<FinishingScheduledMailTestWorker>()
                    .addTag(SCHEDULED_MAIL_DEADLINE_TAG)
                    .build()

            withTimeout(20_000) {
                manager.getWorkInfosByTagFlow(SCHEDULED_MAIL_DEADLINE_TAG).first { jobs -> jobs.all { it.state.isFinished } }
                try {
                    manager.enqueueUniqueWork("$SCHEDULED_MAIL_DEADLINE_TAG-$deadline", ExistingWorkPolicy.KEEP, finishing).await()
                    manager.getWorkInfoByIdFlow(finishing.id).filterNotNull().first { it.state == WorkInfo.State.RUNNING }

                    AndroidScheduledMail.planDeadline(context, deadline, currentWorkId)

                    val jobs = manager.getWorkInfosByTagFlow(SCHEDULED_MAIL_DEADLINE_TAG).first()
                    assertEquals(WorkInfo.State.CANCELLED, jobs.single { it.id == finishing.id }.state)
                    val replacement = jobs.single { !it.state.isFinished }
                    assertEquals(WorkInfo.State.ENQUEUED, replacement.state)

                    AndroidScheduledMail.planDeadline(context, null, currentWorkId)
                    val pruned = manager.getWorkInfoByIdFlow(replacement.id).filterNotNull().first()
                    assertEquals(WorkInfo.State.CANCELLED, pruned.state)
                } finally {
                    manager.cancelAllWorkByTag(SCHEDULED_MAIL_DEADLINE_TAG).await()
                }
            }
        }

    @Test
    fun queuedMessageReachesSmtpThroughWorkManagerWithoutAnActivity() {
        val context = ApplicationProvider.getApplicationContext<MeronApplication>()
        assertTrue(MeronCoreNative.isLoaded())
        MeronCoreNative.initJson(context.filesDir.absolutePath, MeronDbKey.get(context))
        val email = "scheduled-${UUID.randomUUID()}@example.com"
        val submitted = LinkedBlockingQueue<Pair<Long, String>>()
        ServerSocket(0, 2, InetAddress.getByName("127.0.0.1")).use { smtp ->
            val server =
                thread(isDaemon = true) {
                    while (!smtp.isClosed) {
                        val socket = runCatching { smtp.accept() }.getOrNull() ?: break
                        socket.use {
                            it.soTimeout = 5_000
                            val input = it.getInputStream().bufferedReader()
                            val output = it.getOutputStream().bufferedWriter()

                            fun reply(text: String) {
                                output.write("$text\r\n")
                                output.flush()
                            }
                            reply("220 loopback SMTP")
                            while (true) {
                                when (input.readLine()?.substringBefore(' ')?.uppercase()) {
                                    null -> {
                                        break
                                    }

                                    "DATA" -> {
                                        reply("354 End with a dot")
                                        val message = generateSequence { input.readLine() }.takeWhile { it != "." }.joinToString("\n")
                                        reply("250 Queued")
                                        submitted.add(System.currentTimeMillis() / 1000 to message)
                                    }

                                    "QUIT" -> {
                                        reply("221 Bye")
                                        break
                                    }

                                    else -> {
                                        reply("250 OK")
                                    }
                                }
                            }
                        }
                    }
                }
            val account =
                invoke(
                    "account.addPassword",
                    JSONObject()
                        // Nothing answers on the IMAP port, so skip the login check.
                        .put("validate", false)
                        .put("email", email)
                        .put("username", email)
                        .put("imap_host", "127.0.0.1")
                        .put("imap_port", 1)
                        .put("smtp_host", "127.0.0.1")
                        .put("smtp_port", smtp.localPort)
                        .put("tls", false),
                ).getJSONObject("account").getString("id")
            try {
                val at = System.currentTimeMillis() / 1000 + 8
                invoke(
                    "scheduled.create",
                    JSONObject()
                        .put("id", email)
                        .put("account_id", account)
                        .put("to", "recipient@example.com")
                        .put("subject", "Android scheduled mail test")
                        .put("body", "Sent by the scheduled mail worker")
                        .put("send_at", at),
                )
                val delivery = submitted.poll(45, TimeUnit.SECONDS)
                assertNotNull(delivery)
                val (sentAt, message) = checkNotNull(delivery)
                assertTrue(message.contains("Subject: Android scheduled mail test"))
                assertTrue(sentAt >= at)
            } finally {
                invoke("account.remove", JSONObject().put("id", account))
                runCatching { invoke("scheduled.dismiss", JSONObject().put("id", email)) }
                smtp.close()
                server.join(5_000)
            }
        }
    }

    private fun invoke(
        method: String,
        params: JSONObject = JSONObject(),
    ): JSONObject {
        val request = JSONObject().put("id", 1).put("method", method).put("params", params)
        val response = JSONObject(MeronCoreNative.invokeJson(request.toString()))
        assertTrue("$method failed: ${response.optJSONObject("error")}", response.has("result"))
        return response.getJSONObject("result")
    }
}

class FinishingScheduledMailTestWorker(
    context: Context,
    parameters: WorkerParameters,
) : CoroutineWorker(context, parameters) {
    override suspend fun doWork(): Result = awaitCancellation()
}
