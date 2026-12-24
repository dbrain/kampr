package dev.kampr.conversation.git

import dev.kampr.shared.ui.GitAnswer

data class Refusal(val doing: String, val code: String?, val said: String)

fun refusalOf(doing: String, answer: GitAnswer) = Refusal(doing, answer.code, answer.message?.trim().orEmpty().ifEmpty { "The machine did not say why." })

// What to do about it, for the refusals there is something to do about (docs/33).
fun adviceFor(code: String?): String? = when (code) {
    "git_nothing_staged" -> "Nothing is staged. Stage a file, or some lines of one, and commit again."
    "git_conflict" -> "The file has changed since this was read. It has been read again, so pick the lines once more."
    "git_identity" -> "Git has no name or email on that machine. Set user.name and user.email with git config in a terminal there."
    "git_auth" -> "The remote wants a login that only a terminal can give. Push or fetch once from a terminal on that machine."
    "git_rejected" -> "The remote has commits this branch does not. Pull, then push again."
    "git_hook" -> "A hook refused it. This is what it said:"
    else -> null
}
