package dev.kampr.shared.wire

import androidx.compose.runtime.Immutable
import kotlinx.serialization.EncodeDefault
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.descriptors.elementNames
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonTransformingSerializer

// docs/38 §4: the hub's automations. Triggers, their fields, actions and outcomes are all open to
// more words, and are drawn from what is announced here.
@Immutable
@Serializable
data class Autos(
    val paused: Boolean = false,
    @Serializable(with = AutoTriggerList::class) val triggers: List<AutoTrigger> = emptyList(),
    @Serializable(with = AutoActionList::class) val actions: List<AutoAction> = emptyList(),
    // The fields that may go into a command or a prompt.
    @Serializable(with = StringList::class) val fills: List<String> = emptyList(),
    @Serializable(with = AutoRuleList::class) val rules: List<AutoRule> = emptyList(),
    @Serializable(with = AutoWaitingList::class) val waiting: List<AutoWaiting> = emptyList(),
    @Serializable(with = AutoLogList::class) val log: List<AutoLogged> = emptyList(),
    // What starts by itself once it can.
    @Serializable(with = AutoQueueList::class) val queue: List<AutoQueued> = emptyList(),
    @Serializable(with = AutoStarterList::class) val starters: List<AutoStarter> = emptyList(),
)

@Immutable
@Serializable
data class AutoTrigger(
    val name: String,
    val source: String = "",
    val label: String = "",
    @Serializable(with = AutoFieldList::class) val fields: List<AutoField> = emptyList(),
)

@Immutable
@Serializable
data class AutoField(
    val name: String,
    val label: String = "",
    @Serializable(with = StringList::class) val values: List<String> = emptyList(),
)

@Immutable
@Serializable
data class AutoAction(val name: String, val label: String = "")

// `rest` is what a newer hub keeps in a rule and this client cannot read: `auto.set` replaces the
// rule whole, so it goes back with it.
@OptIn(ExperimentalSerializationApi::class)
@Immutable
@Serializable
data class AutoRule(
    val id: String? = null,
    @EncodeDefault val name: String = "",
    @EncodeDefault @Serializable(with = StringList::class) val on: List<String> = emptyList(),
    @EncodeDefault @Serializable(with = AutoTestList::class) val `when`: List<AutoTest> = emptyList(),
    @EncodeDefault @Serializable(with = AutoActList::class) val `do`: List<AutoAct> = emptyList(),
    @EncodeDefault val enabled: Boolean = true,
    val builtin: Boolean = false,
    @EncodeDefault val start: String = AUTO_START,
    val most: Int? = null,
    val once: Boolean = false,
    val until: Long? = null,
    val about: String? = null,
    // Seconds of quiet first, and how many may be going together: absent is one, and 0 any number.
    val wait: Int? = null,
    @SerialName("at_once") val atOnce: Int? = null,
    val rest: JsonObject = NOTHING,
)

@OptIn(ExperimentalSerializationApi::class)
@Immutable
@Serializable
data class AutoTest(
    val field: String,
    @EncodeDefault val `is`: String = "is",
    @EncodeDefault val value: String = "",
    val rest: JsonObject = NOTHING,
)

@Immutable
@Serializable
data class AutoAct(
    val act: String,
    val node: String? = null,
    @Serializable(with = StringList::class) val args: List<String> = emptyList(),
    val cwd: String? = null,
    val pane: String? = null,
    val text: String? = null,
    val rest: JsonObject = NOTHING,
)

@Immutable
@Serializable
data class AutoWaiting(
    val id: String,
    val rule: String? = null,
    val name: String = "",
    val title: String = "",
    val at: Long = 0,
    val does: String = "",
    val url: String? = null,
    val says: String = "",
)

// `on` is the name of the machine it waits for, and `due` when its quiet is over.
@Immutable
@Serializable
data class AutoQueued(
    val id: String,
    val rule: String? = null,
    val name: String = "",
    val says: String = "",
    val title: String = "",
    val at: Long = 0,
    val does: String = "",
    val why: String = "",
    val due: Long? = null,
    val on: String? = null,
    val url: String? = null,
)

// A whole rule but for a `node` or a `pane` that is empty, for the person to choose.
@Immutable
@Serializable
data class AutoStarter(val label: String, @Serializable(with = WholeAutoRule::class) val rule: AutoRule)

@Immutable
@Serializable
data class AutoLogged(
    val at: Long = 0,
    val rule: String? = null,
    val name: String = "",
    val title: String = "",
    val outcome: String = "",
    val why: String? = null,
    val pane: String? = null,
    val url: String? = null,
)

@Immutable
@Serializable
data class AutoAbout(
    val source: String = "",
    val title: String = "",
    val fields: Map<String, JsonElement> = emptyMap(),
    @Serializable(with = StringList::class) val rules: List<String> = emptyList(),
)

@Immutable
@Serializable
data class AutoWould(val title: String = "", val at: Long = 0, val does: String = "")

const val AUTO_START = "auto"
const val AUTO_TAP = "tap"

const val ACT_NOTIFY = "notify"
const val ACT_RUN = "run"
const val ACT_PROMPT = "prompt"

private val NOTHING = JsonObject(emptyMap())

private const val REST = "rest"

@OptIn(ExperimentalSerializationApi::class)
internal open class KeepsTheRest<T : Any>(plain: KSerializer<T>) : JsonTransformingSerializer<T>(plain) {
    private val known = plain.descriptor.elementNames.toSet() - REST

    override fun transformDeserialize(element: JsonElement): JsonElement {
        val held = element as? JsonObject ?: return element
        val (read, rest) = held.entries.partition { it.key in known }
        return JsonObject(read.associate { it.toPair() } + (REST to JsonObject(rest.associate { it.toPair() })))
    }

    override fun transformSerialize(element: JsonElement): JsonElement {
        val held = element as? JsonObject ?: return element
        return JsonObject(held - REST + (held[REST] as? JsonObject).orEmpty())
    }
}

internal object WholeAutoRule : KeepsTheRest<AutoRule>(AutoRule.serializer())

private object WholeAutoTest : KeepsTheRest<AutoTest>(AutoTest.serializer())

private object WholeAutoAct : KeepsTheRest<AutoAct>(AutoAct.serializer())

object AutoTriggerList : LenientList<AutoTrigger>(AutoTrigger.serializer())

object AutoFieldList : LenientList<AutoField>(AutoField.serializer())

object AutoActionList : LenientList<AutoAction>(AutoAction.serializer())

object AutoRuleList : LenientList<AutoRule>(WholeAutoRule)

object AutoTestList : LenientList<AutoTest>(WholeAutoTest)

object AutoActList : LenientList<AutoAct>(WholeAutoAct)

object AutoWaitingList : LenientList<AutoWaiting>(AutoWaiting.serializer())

object AutoQueueList : LenientList<AutoQueued>(AutoQueued.serializer())

object AutoStarterList : LenientList<AutoStarter>(AutoStarter.serializer())

object AutoLogList : LenientList<AutoLogged>(AutoLogged.serializer())

object AutoWouldList : LenientList<AutoWould>(AutoWould.serializer())
