package dev.kampr.shared.wire

import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.put

// docs/38 §4. `node` is always the node this client is connected to, and `key` is a pull request's
// address or a pane's, machine's or container's id.
sealed interface AutoOp : ManageOp {
    val node: String

    data class ListAll(override val node: String) : AutoOp {
        override val op: String get() = LIST
    }

    data class SetRule(override val node: String, val rule: AutoRule) : AutoOp {
        override val op: String get() = SET
    }

    data class Drop(override val node: String, val id: String) : AutoOp {
        override val op: String get() = DROP
    }

    data class Pause(override val node: String, val on: Boolean) : AutoOp {
        override val op: String get() = PAUSE
    }

    data class About(override val node: String, val key: String) : AutoOp {
        override val op: String get() = ABOUT
    }

    data class Try(override val node: String, val rule: AutoRule) : AutoOp {
        override val op: String get() = TRY
    }

    // A kept rule goes by its id and one that was never saved goes whole.
    data class Now(override val node: String, val rule: AutoRule, val key: String) : AutoOp {
        override val op: String get() = NOW
    }

    data class Run(override val node: String, val id: String) : AutoOp {
        override val op: String get() = RUN
    }

    data class Dismiss(override val node: String, val id: String) : AutoOp {
        override val op: String get() = DISMISS
    }

    companion object {
        const val LIST = "auto.list"
        const val SET = "auto.set"
        const val DROP = "auto.drop"
        const val PAUSE = "auto.pause"
        const val ABOUT = "auto.about"
        const val TRY = "auto.try"
        const val NOW = "auto.now"
        const val RUN = "auto.run"
        const val DISMISS = "auto.dismiss"
    }
}

internal fun JsonObjectBuilder.auto(op: AutoOp) {
    put("node", op.node)
    fun whole(rule: AutoRule) = put("rule", Wire.json.encodeToJsonElement(WholeAutoRule, rule))
    when (op) {
        is AutoOp.ListAll -> Unit

        is AutoOp.SetRule -> whole(op.rule)

        is AutoOp.Drop -> put("id", op.id)

        is AutoOp.Pause -> put("mode", if (op.on) "on" else "off")

        is AutoOp.About -> put("key", op.key)

        is AutoOp.Try -> whole(op.rule)

        is AutoOp.Now -> {
            if (op.rule.id != null) put("id", op.rule.id) else whole(op.rule)
            put("key", op.key)
        }

        is AutoOp.Run -> put("id", op.id)

        is AutoOp.Dismiss -> put("id", op.id)
    }
}
