package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.Rule
import jp.nonbili.meron.shared.RuleMatches
import jp.nonbili.meron.shared.RuleStatus
import jp.nonbili.meron.shared.parseRuleCountResponse
import jp.nonbili.meron.shared.parseRuleMatchesResponse
import jp.nonbili.meron.shared.parseRuleSourceResponse
import jp.nonbili.meron.shared.parseRuleStatusResponse
import jp.nonbili.meron.shared.parseRulesResponse
import jp.nonbili.meron.shared.requireCoreOk
import jp.nonbili.meron.shared.rulesSaveConflicted
import kotlinx.coroutines.withContext

/** The saved rules, or null if they could not be read. */
internal suspend fun MeronMobileState.loadRules(): List<Rule>? =
    runCatching {
        parseRulesResponse(requireCoreOk(withContext(ioDispatcher) { MobileMailCommandClient(core).rules() }))
    }.getOrNull()

internal suspend fun MeronMobileState.parseRuleSource(source: String): Rule? =
    runCatching {
        val response = requireCoreOk(withContext(ioDispatcher) { MobileMailCommandClient(core).parseRule(source) })
        parseRulesResponse(response).singleOrNull()
    }.getOrNull()

internal suspend fun MeronMobileState.ruleSource(rule: Rule): String? =
    runCatching {
        parseRuleSourceResponse(requireCoreOk(withContext(ioDispatcher) { MobileMailCommandClient(core).ruleSource(rule) }))
    }.getOrNull()

internal data class RulesSaveResult(
    val rules: List<Rule>,
    val conflict: Boolean,
)

internal suspend fun MeronMobileState.saveRules(rules: List<Rule>): List<Rule>? = saveRules(rules, null)?.rules

/** The current rules, or null if the core refused the save. */
internal suspend fun MeronMobileState.saveRules(
    rules: List<Rule>,
    expectedRules: List<Rule>?,
): RulesSaveResult? =
    runCatching {
        val response = requireCoreOk(withContext(ioDispatcher) { MobileMailCommandClient(core).setRules(rules, expectedRules) })
        RulesSaveResult(parseRulesResponse(response), rulesSaveConflicted(response))
    }.getOrNull()

internal suspend fun MeronMobileState.ruleMatches(id: String): RuleMatches? =
    runCatching {
        parseRuleMatchesResponse(requireCoreOk(withContext(ioDispatcher) { MobileMailCommandClient(core).ruleMatches(id) }))
    }.getOrNull()

internal suspend fun MeronMobileState.runRule(id: String): Int? =
    runCatching {
        parseRuleCountResponse(requireCoreOk(withContext(ioDispatcher) { MobileMailCommandClient(core).runRule(id) }))
    }.getOrNull()

internal suspend fun MeronMobileState.loadRuleStatus(): RuleStatus? =
    runCatching {
        parseRuleStatusResponse(requireCoreOk(withContext(ioDispatcher) { MobileMailCommandClient(core).ruleStatus() }))
    }.getOrNull()

internal suspend fun MeronMobileState.stopRule(id: String): Boolean = runCatching { requireCoreOk(withContext(ioDispatcher) { MobileMailCommandClient(core).stopRule(id) }) }.isSuccess
