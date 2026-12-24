package dev.kampr.shared.wire

import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.add
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray

enum class ApplyTo(val wire: String) { Index("index"), Worktree("worktree") }

// docs/33. `root` is the repository's top directory as its summary gave it, and `paths` are relative
// to it.
sealed interface GitOp : ManageOp {
    val node: String
    val root: String

    data class Stage(override val node: String, override val root: String, val paths: List<String>) : GitOp {
        override val op: String get() = STAGE
    }

    data class Unstage(override val node: String, override val root: String, val paths: List<String>) : GitOp {
        override val op: String get() = UNSTAGE
    }

    data class Discard(override val node: String, override val root: String, val paths: List<String>) : GitOp {
        override val op: String get() = DISCARD
    }

    data class Apply(
        override val node: String,
        override val root: String,
        val patch: String,
        val to: ApplyTo,
        val reverse: Boolean = false,
    ) : GitOp {
        override val op: String get() = APPLY
    }

    data class Commit(override val node: String, override val root: String, val message: String, val amend: Boolean = false) : GitOp {
        override val op: String get() = COMMIT
    }

    data class Switch(override val node: String, override val root: String, val branch: String, val create: Boolean = false) : GitOp {
        override val op: String get() = SWITCH
    }

    data class Fetch(override val node: String, override val root: String) : GitOp {
        override val op: String get() = FETCH
    }

    data class Pull(override val node: String, override val root: String) : GitOp {
        override val op: String get() = PULL
    }

    data class Push(override val node: String, override val root: String) : GitOp {
        override val op: String get() = PUSH
    }

    data class OpenPr(
        override val node: String,
        override val root: String,
        val title: String,
        val body: String,
        val draft: Boolean = false,
        val base: String? = null,
    ) : GitOp {
        override val op: String get() = PR
    }

    companion object {
        const val STAGE = "git.stage"
        const val UNSTAGE = "git.unstage"
        const val DISCARD = "git.discard"
        const val APPLY = "git.apply"
        const val COMMIT = "git.commit"
        const val SWITCH = "git.switch"
        const val FETCH = "git.fetch"
        const val PULL = "git.pull"
        const val PUSH = "git.push"
        const val PR = "git.pr"
    }
}

internal fun JsonObjectBuilder.git(op: GitOp) {
    put("node", op.node)
    put("root", op.root)
    fun paths(paths: List<String>) = putJsonArray("paths") { paths.forEach { add(it) } }
    when (op) {
        is GitOp.Stage -> paths(op.paths)

        is GitOp.Unstage -> paths(op.paths)

        is GitOp.Discard -> paths(op.paths)

        is GitOp.Apply -> {
            put("patch", op.patch)
            put("to", op.to.wire)
            if (op.reverse) put("reverse", true)
        }

        is GitOp.Commit -> {
            put("message", op.message)
            if (op.amend) put("amend", true)
        }

        is GitOp.Switch -> {
            put("branch", op.branch)
            if (op.create) put("create", true)
        }

        is GitOp.Fetch, is GitOp.Pull, is GitOp.Push -> Unit

        is GitOp.OpenPr -> {
            put("title", op.title)
            put("body", op.body)
            if (op.draft) put("draft", true)
            op.base?.let { put("base", it) }
        }
    }
}
