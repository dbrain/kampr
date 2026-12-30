package dev.kampr.shared.net

import androidx.compose.runtime.Immutable
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

@Serializable
enum class FsKind {
    @SerialName("dir")
    Dir,

    @SerialName("file")
    File,

    @SerialName("link")
    Link,

    @SerialName("other")
    Other,
}

@Serializable
data class FsEntry(
    val name: String,
    val kind: FsKind = FsKind.Other,
    @SerialName("target_kind") val targetKind: FsKind? = null,
    val bytes: Long? = null,
    val mtime: Long? = null,
    val git: String? = null,
) {
    val isDir: Boolean get() = kind == FsKind.Dir || (kind == FsKind.Link && targetKind == FsKind.Dir)
}

@Serializable
data class RepoHead(
    val root: String,
    val branch: String? = null,
    val head: String? = null,
    val upstream: String? = null,
    val ahead: Int = 0,
    val behind: Int = 0,
    val changed: Int = 0,
)

@Immutable
@Serializable
data class FsListing(
    val path: String,
    val parent: String? = null,
    val home: String? = null,
    val entries: List<FsEntry> = emptyList(),
    val truncated: Boolean = false,
    val repo: RepoHead? = null,
)

@Serializable
data class RepoChange(
    val path: String,
    val abs: String,
    val staged: String = " ",
    val unstaged: String = " ",
    val orig: String? = null,
    val conflict: Boolean = false,
)

@Serializable
data class RepoCommit(
    val sha: String,
    val short: String,
    val subject: String = "",
    val author: String = "",
    val `when`: Long = 0,
)

@Serializable
data class RepoSummary(
    val root: String,
    val branch: String? = null,
    val head: String? = null,
    val upstream: String? = null,
    val ahead: Int = 0,
    val behind: Int = 0,
    val changes: List<RepoChange> = emptyList(),
    // The lines of `changes`. Absent from a node that predates them.
    val added: Long? = null,
    val removed: Long? = null,
    val log: List<RepoCommit> = emptyList(),
    // docs/33. `doing` is the merge, rebase, cherry-pick or revert the repository is part way
    // through, and all of these are absent from a node that predates them.
    val branches: List<RepoBranch> = emptyList(),
    val remote: Boolean = false,
    val doing: String? = null,
    // The branch this one's own commits are counted from. Absent where there is nothing to count, and
    // from a node that cannot answer the diff since it.
    val base: String? = null,
    val pr: RepoPr? = null,
    // What `prs.one` calls this repository. Absent where its remote is not a host and a path of two.
    val repo: String? = null,
)

@Serializable
data class RepoBranch(val name: String, val upstream: String? = null, val current: Boolean = false)

@Serializable
data class RepoPr(val number: Int, val url: String, val state: String = "", val draft: Boolean = false)

// A kind a newer node invents reads as `other` rather than failing the whole listing.
private val json = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
    explicitNulls = false
}

fun decodeListing(bytes: ByteArray): FsListing? = runCatching { json.decodeFromString<FsListing>(bytes.decodeToString()) }.getOrNull()

fun decodeRepo(bytes: ByteArray): RepoSummary? = runCatching { json.decodeFromString<RepoSummary>(bytes.decodeToString()) }.getOrNull()

@Serializable
data class FsFound(val matches: List<String> = emptyList(), val truncated: Boolean = false)

fun decodeFound(bytes: ByteArray): FsFound? = runCatching { json.decodeFromString<FsFound>(bytes.decodeToString()) }.getOrNull()

@Serializable
data class FsNamed(val path: String, val dir: Boolean = false)

@Immutable
@Serializable
data class FsNames(
    val matches: List<FsNamed> = emptyList(),
    val truncated: Boolean = false,
    val indexed: Int = 0,
    val cut: Boolean = false,
)

fun decodeNames(bytes: ByteArray): FsNames? = runCatching { json.decodeFromString<FsNames>(bytes.decodeToString()) }.getOrNull()

// Path forms are routed by node id alone, so a node with no pane on screen is still browsable.
fun anchorPane(nodeId: String): String = "$nodeId/_"
