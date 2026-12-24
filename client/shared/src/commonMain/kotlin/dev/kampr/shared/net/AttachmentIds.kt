package dev.kampr.shared.net

import kotlin.io.encoding.Base64

// The separator every attachment id has used since the first build that minted one. Not a path
// separator, not legal in a JSON string, and not something a filename can hold.
private const val SEPARATOR = '\u001F'

// A record id is five separator-delimited fields, so the **number** of fields is what tells the
// forms apart and every id an installed client is holding decodes to what it always did. These two
// are the forms a *client* builds: it saw a path in a tool call and wants what is at it.
private const val FILE = "file"
private const val DIFF = "diff"
private const val LS = "ls"
private const val REPO = "repo"
private const val SHOW = "show"
private const val COMMIT = "commit"
private const val BRANCH = "branch"
private const val STAGED = "staged"
private const val UNSTAGED = "unstaged"
private const val IGNORE_SPACE = "w"
private const val ZIP = "zip"
private const val FIND = "find"
private const val NAMES = "names"
private const val GRAPHIC = "img"
private const val ORIGINAL = "imgsrc"

// The node's own ceiling on an id, applied here as well so a path that could never resolve is
// never offered as though it could.
private const val LONGEST_ID = 4096

// base64url with no padding, which is the alphabet the route reads and leaves an id as one path
// segment with nothing in it a URL minds.
private fun mint(tag: String, vararg fields: String): String = Base64.UrlSafe.encode((listOf(tag) + fields).joinToString(SEPARATOR.toString()).encodeToByteArray()).trimEnd('=')

fun fileAttachmentId(path: String): String = mint(FILE, path)

// The same path, asked about rather than read: what git says has changed in it since HEAD.
fun diffAttachmentId(path: String): String = mint(DIFF, path)

fun stagedAttachmentId(path: String, ignoreSpace: Boolean = false): String = patchId(STAGED, path, ignoreSpace)

fun unstagedAttachmentId(path: String, ignoreSpace: Boolean = false): String = patchId(UNSTAGED, path, ignoreSpace)

// A field of its own rather than another tag, so a node that predates it refuses the id and the
// plain one can be asked for in its place.
private fun patchId(tag: String, path: String, ignoreSpace: Boolean) = if (ignoreSpace) mint(tag, path, IGNORE_SPACE) else mint(tag, path)

fun zipAttachmentId(dir: String): String = mint(ZIP, dir)

fun lsAttachmentId(dir: String): String = mint(LS, dir)

fun repoAttachmentId(path: String): String = mint(REPO, path)

fun showAttachmentId(path: String, rev: String): String = mint(SHOW, path, rev)

fun commitAttachmentId(repo: String, sha: String, ignoreSpace: Boolean = false): String = if (ignoreSpace) mint(COMMIT, repo, sha, IGNORE_SPACE) else mint(COMMIT, repo, sha)

// Every commit since the summary's `base`, as one patch answered the way a commit's is.
fun branchAttachmentId(root: String, ignoreSpace: Boolean = false): String = patchId(BRANCH, root, ignoreSpace)

fun findAttachmentId(base: String, tail: String): String = mint(FIND, base, tail)

fun namesAttachmentId(base: String, query: String): String = mint(NAMES, base, query)

// A kitty image id is a u32 on the node, so the top bit travels as part of the number.
fun graphicAttachmentId(image: Int): String = mint(GRAPHIC, image.toUInt().toString())

// What that picture was drawn from, when the node keeps it: a program draws a thumbnail of what
// it was handed. The node falls back to the picture itself (docs/32).
fun originalPictureAttachmentId(image: Int): String = mint(ORIGINAL, image.toUInt().toString())

// The path an id this client minted names, which is how the file viewer asks for the diff beside
// the file without being handed the path twice. A record id — five fields, minted by a node —
// answers null, because there is no path in one.
fun pathOfAttachmentId(id: String): String? {
    if (id.isEmpty() || id.length > LONGEST_ID) return null
    val padded = id + "=".repeat((4 - id.length % 4) % 4)
    val text = runCatching { Base64.UrlSafe.decode(padded).decodeToString() }.getOrNull() ?: return null
    val fields = text.split(SEPARATOR)
    if (fields.size != 2) return null
    val (tag, path) = fields
    return path.takeIf { it.isNotEmpty() && (tag == FILE || tag == DIFF) }
}

// A path the **node** derived and a reader cannot dispute — a tool card's summary, filled from
// `file_path`/`path` for every Read, Edit and Write, or a diff block's own path. Absolute or
// anchored at the node's home, because those are the only two the route resolves: a relative path
// is refused there rather than guessed at against whatever directory the node happens to have been
// started in.
//
// Deliberately not a search through prose. Detecting a path in a sentence is a guess about
// English, and a guess that offers to fetch a file is worse than not offering one.
fun filePathOf(text: String?): String? {
    val path = text?.trim() ?: return null
    if (path.length > LONGEST_ID / 2) return null
    if (path.any { it.code < 0x20 }) return null
    if (path.endsWith('/')) return null
    return path.takeIf { it.startsWith('/') || it.startsWith("~/") }
}
