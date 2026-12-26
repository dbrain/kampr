package dev.kampr.terminal.view

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import dev.kampr.terminal.render.Selection
import dev.kampr.terminal.render.Steps
import dev.kampr.terminal.render.Target
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

// Probe #60: re-shaping at every intermediate zoom collapses the run cache to ~51% and drops 8.5%
// of frames at 200x50, so a pinch scales a layer and only the settled zoom re-shapes. Pan is a
// plain origin offset with no re-shaping, so it is applied straight to the committed state —
// putting it in the layer too would translate already-painted rows and leave the newly revealed
// ones blank until the finger lifts.
@Stable
class TerminalViewState {
    var zoom by mutableFloatStateOf(0f)
        private set
    var panX by mutableFloatStateOf(0f)
    var scrollY by mutableFloatStateOf(0f)

    var layerScale by mutableFloatStateOf(1f)
        private set
    var layerTx by mutableFloatStateOf(0f)
        private set
    var layerTy by mutableFloatStateOf(0f)
        private set

    var pinching by mutableStateOf(false)
        private set
    var sheetOpen by mutableStateOf(false)

    // Whether a controller is being held open on this pane by `pane.size`. Session-local and never
    // persisted, unlike `remembered`: a held pane is one the desk cannot reshape (#18) and renders
    // wrong at (#298), so it has to be asked for again every time rather than remembered into.
    var sizeHeld by mutableStateOf(false)

    // The operator's answer to "hold this pane at my view's size", ahead of the stored one so a
    // flick of the switch is felt before the node's `prefs` frame comes back. `null` is nobody
    // having answered yet, which is what lets the viewport decide (ADR 0013).
    var matchView by mutableStateOf<Boolean?>(null)

    // The same, for re-laying a native pane at this view's width rather than reshaping it.
    var reflowView by mutableStateOf<Boolean?>(null)

    // Whether the node took this view's standing claim, as opposed to whether one was wanted.
    var matchHeld by mutableStateOf(false)

    val holdsPane: Boolean get() = matchHeld || sizeHeld
    var selection by mutableStateOf<Selection?>(null)
    var blockSelect by mutableStateOf(false)
    var mouseSelections by mutableIntStateOf(0)

    // What the selection could have been instead, while it is still what a press made it.
    var words by mutableStateOf<Steps<Selection>?>(null)
        private set

    fun select(steps: Steps<Selection>?) {
        words = steps
        selection = steps?.here
    }

    // What was hit, where it sits on the grid so it can be washed, and where the pointer was so the
    // affordance can be put beside it rather than a screen away. Set together because they are read
    // together: a target with a stale span is a wash over the wrong path.
    data class Aimed(val target: Target, val span: Selection?)

    var aimed by mutableStateOf<Steps<Aimed>?>(null)
        private set
    val target: Target? get() = aimed?.here?.target
    val targetSpan: Selection? get() = aimed?.here?.span
    var targetAt by mutableStateOf<Offset?>(null)
        private set

    fun aim(steps: Steps<Aimed>?, at: Offset?) {
        aimed = steps
        targetAt = if (steps == null) null else at
    }

    fun aimOff() = aim(null, null)

    // Where a right-click landed, and the whole of the grid's context menu state. Session-local
    // and never persisted: a menu is a gesture that has not finished yet.
    var menuAt by mutableStateOf<Offset?>(null)
    var followCursor by mutableStateOf(true)
    var remembered by mutableStateOf(true)

    var velocityX = 0f
    var velocityY = 0f
    var minPanX = 0f
    var maxScroll = 0f

    // How far up a hand may take the surface while the pane's program has the wheel. Above it is
    // nothing of the program's screen (TerminalView sets it).
    var ceiling = Float.POSITIVE_INFINITY

    // Where a hand may go, and the half of the drag's clamp that `maxScroll` is not. Zero is the
    // bottom of the *grid*, and a herdr pane is as tall as the desk made it — so on a pane whose
    // output stops above the last row, everything between the end of the record and the end of the
    // grid is blank tail, and letting a hand travel into it hands the operator a screenful of
    // nothing and no way to tell that it is not the pane being broken. The end of what there is to
    // read is the end of the travel.
    var contentFloor = 0f

    // How tall the rectangle this surface is shown in is, which is the distance that tells a
    // reader of history from a watcher of the pane. It is a property of the screen rather than of
    // the pane, so it is written from the composition beside the band.
    var viewportHeight = 0f

    // Where the surface rests while it follows, and nothing else. It was also the *floor of the
    // drag*, and that is the half that had to go: on a grid taller than the viewport with the
    // caret above the bottom of it, clamping a hand at the floor put the last rows of the pane
    // out of reach altogether — the wheel stopped early and every caret move re-clamped whatever
    // the hand had won back. The report was "keeps bouncing around and landing back where i last
    // typed instead of the bottom of the screen". The band governs the surface only while it is
    // following, which is the thing the band was for; a hand answers to `contentFloor`, which is
    // the end of the record rather than the end of the grid.
    var band = CaretBand(0f, 0f)

    // Whether the viewport is riding the live edge rather than parked somewhere a reader put it.
    // A hand is the only thing that sets it: the surface itself rests anywhere in the caret band
    // while it follows, so its position is no longer the answer to "is this a reader's viewport" —
    // where the reader's hand last let go is.
    var following by mutableStateOf(true)
        private set

    var flings by mutableIntStateOf(0)
        private set

    var flungFrom = Offset.Zero
        private set

    fun fling(from: Offset, velocity: Offset) {
        flungFrom = from
        velocityX = velocity.x
        velocityY = velocity.y
        flings++
    }

    val displayZoom: Float get() = zoom * layerScale

    // Snapshot state for the reason the ring and the cell buffer are: it is read in
    // `TerminalView`'s composition body, where it picks whether the view grid is counted in base
    // cells or drawn ones — and that grid is what the standing hold claims the pane at. `rescale`
    // writes `zoom` on the same call and so invalidates incidentally today, which is the only
    // reason nothing has gone wrong; a zoom that lands on the value it already had writes nothing,
    // and then the flag moves with nothing watching it.
    var chosen by mutableStateOf(false)
        private set

    // The opening scroll is re-derived as history, prefs and the measured insets land — all of
    // which arrive after the first paint. Once the reader has moved the viewport themselves that
    // re-derivation is a yank, and `chosen` does not cover it: it means "picked a zoom", which a
    // reader who has only ever dragged never does.
    var scrolled = false
        private set

    // The live edge is not scroll zero. The floor holds the surface off the bottom of the grid by
    // however far the caret sits above it, so a hand that lets go at the edge of a shell pane lets
    // go at a positive scrollY — which is what every "did they land on the edge" test here has to
    // ask about, and the reason they all ask it through this.
    //
    // *At* the floor rather than at-or-below it, now that below it is somewhere a hand can be. A
    // reader who dragged past the live edge to read the tail of the grid is parked there on
    // purpose, and reading that as "back on the live edge" is what bounced them straight back to
    // the caret. Typing is what re-arms it from anywhere — `followAgain`.
    private val atLiveEdge: Boolean get() = abs(scrollY - band.floor) <= FOLLOW_SLACK

    // A change of cell size invalidates every distance across this surface, and the opening one is
    // measured twice: the first composition lays out at the placeholder 13sp and the font re-probe
    // corrects it a few frames later — on a 90-row pane, from 18 pixels a row to 10 (#380). Nothing about
    // the scroll taken against the first is worth carrying into the second, and the floor is not a
    // linear function of the cell, so a follower is placed again rather than scaled or clamped. A
    // reader who has taken the viewport keeps what they took.
    fun placeOnFloor(floor: Float) {
        if (following) scrollY = floor
        restedFloor = floor
    }

    // The floor the surface was last held against, which is what says whether a follower is *on*
    // it — `band` has already moved by the time anybody asks.
    private var restedFloor = 0f

    // **A follower on the floor rides it, both ways.** The band pushes a surface up whenever the
    // floor rises past it, so a floor that dropped and left the surface where it was is a ratchet:
    // Claude drawing its session bottom-anchored after the trust prompt, or growing its footer, or
    // pi opening a list under its composer, each took the bottom of the screen away and nothing but
    // leaving the pane gave it back — the operator's *"the pane seems to lose the bottom of the
    // claude screen"*. Both readings the floor is made of are settled before it moves
    // (`TerminalView`), so a sweep or a blank-and-rewrite still moves nothing.
    //
    // A send re-arms the same move from *anywhere* in the band, once, because the answer to a byte
    // can sit below a caret the surface was resting above (#547).
    fun rest(band: CaretBand) {
        val onTheFloor = abs(scrollY - restedFloor) <= FOLLOW_SLACK
        if ((onTheFloor || reanchor) && scrollY > band.floor) {
            scrollY = band.floor
            reanchor = false
        }
        scrollY = scrollY.coerceIn(band.floor, band.ceiling)
        restedFloor = band.floor
    }

    // Typing is a request to be shown what you typed, and it is the only way back to the live edge
    // from a viewport a hand has taken: a drag no longer lands on the floor by being clamped there,
    // so nothing else can put a reader back on it exactly. Every byte this client sends the pane
    // arms it, which is the same bargain the horizontal axis makes in `chaseCursor` — and the same
    // bargain on the axis the hand took. A line that runs off the right edge while typing is the
    // request itself, and a `pannedAway` that survived the last manual scroll is what kept the
    // surface from answering it: the caret takes the axis back by arriving on screen, and a caret
    // off screen never does, so a keystroke is what has to say the hand is done owning it.
    fun followAgain() {
        following = true
        pannedAway = false
    }

    // The one-shot half of the same bargain, for the request the band cannot answer: the answer
    // to what the operator typed can sit *below* the caret (a selector whose search line takes
    // the caret and whose options sit under it), and a band that keeps the caret on screen lets
    // the surface rest where those options are off the bottom of the screen. Armed by a send,
    // spent by the surface landing on the floor, and spent again the moment the floor rises back
    // over the surface, so a request whose answer closed is owed nothing further.
    var reanchor by mutableStateOf(false)
        private set

    fun reanchor() {
        reanchor = true
    }

    // Rows leaving the live grid extend the surface *below* a reader parked in history, and
    // scrollY is measured from that bottom — so standing still means moving with it. A reader
    // pinned to the bottom is pinned deliberately and must not be carried off it.
    //
    // Asked of `following` rather than of the position, because a surface that is following rests
    // anywhere in the caret band and a positive scrollY is no longer evidence of a hand. Reading
    // it as one carried a follower off the output it was following, which is #175 again by a
    // different route (#380).
    // A reader who is not in history is the exception, and it is the operator's report — twice.
    // First *"launching docker commands has the terminal scroll up and I need to manually scroll
    // down"*, and then, when a guard at the very bottom of the grid was not enough: *"it never
    // corrected without me manually scrolling, the second jump took me further up"*, once per batch
    // of rows that scrolled off.
    //
    // **The live edge is the line, not the bottom of the grid.** A hand may travel below the edge,
    // down to the end of the record (#428), so the whole span between the two is somewhere a wheel
    // lands — three rows a notch — and nothing about stopping there says "take me back to
    // history". Everyone inside it is watching the newest output. Carrying them is carrying them
    // away from the thing they are watching, permanently, because nothing but typing brings a
    // parked reader back.
    //
    // Above the edge is history, and a reader there is anchored to their rows: that is what the
    // carry is for and it still happens.
    fun carryHistory(rowsAdded: Int, cellHeight: Float) {
        if (rowsAdded == 0 || following || watchingTheLiveEdge) return
        scrollY = (scrollY + rowsAdded * cellHeight).coerceAtLeast(0f)
    }

    // **A screenful, and it used to be half a pixel.** `following` is cleared by one notch of the
    // wheel and nothing but typing sets it again, so it outlives leaving the pane, the conversation
    // view, and the hour in between — which is why the operator could say, accurately, that they had
    // not scrolled. What made the stale flag cost anything is this line: on a pane matched to the
    // view the live edge *is* scroll zero, so `floor + FOLLOW_SLACK` gave a reader half a pixel of
    // forgiveness and called everyone else a reader of history. Measured on the hub's own pane
    // while the operator worked (probe #504): one notch off the edge, 87 rows of `adb` output into
    // the ring, and the carry took three rows to **ninety** — *"things are just jumping around
    // constantly"*.
    //
    // The carry is for somebody who went back to read, and holding their rows still is exactly
    // right for them. Somebody sitting at the bottom watching a command run is not reading
    // anything, and holding them still is what walks the pane out from under them. Inside a
    // screenful of the live edge is the bottom of the pane; past it is its history.
    private val watchingTheLiveEdge: Boolean get() = scrollY <= band.floor + viewportHeight

    // Both axes take the delta with the same sign: the surface goes where the finger goes. The
    // vertical one was subtracted, which made dragging down mean "newer" on a surface whose
    // horizontal drag already meant "the sheet moves with me".
    //
    // Answers with the part of `dy` the surface had no room for, which belongs to whatever is
    // drawing the pane.
    fun scrollBy(dx: Float, dy: Float): Float {
        scrolled = true
        if (dx != 0f) pannedAway = true
        panX = (panX + dx).coerceIn(minPanX, 0f)
        val wanted = scrollY + dy
        val reached = clampScroll(wanted)
        val spent = reached == scrollY
        scrollY = reached
        following = atLiveEdge
        return if (spent) dy else (wanted - reached).coerceIn(min(dy, 0f), max(dy, 0f))
    }

    // Puts a row in the middle of what is shown. Past `ceiling` too: that keeps a hand's travel for
    // the program, and this is asked for by name.
    fun show(fromBottom: Int, cellHeight: Float, pan: Float?) {
        scrolled = true
        scrollY = ((fromBottom + 0.5f) * cellHeight - viewportHeight / 2).coerceIn(min(contentFloor, maxScroll), max(maxScroll, 0f))
        following = atLiveEdge
        pan?.let {
            panX = it
            pannedAway = true
        }
    }

    // The two ends of the surface a hand is allowed between. `contentFloor` is clamped under
    // `maxScroll` rather than trusted against it because the two are written from different points
    // of one composition, and a frame in which the content floor is a rectangle old is a frame in
    // which it can be the larger of the two.
    private fun clampScroll(value: Float): Float {
        val low = min(contentFloor, maxScroll)
        return value.coerceIn(low, max(min(maxScroll, ceiling), max(low, 0f)))
    }

    // The horizontal half of `following`, and it was missing. `followCursorPan` puts the caret a
    // margin in from the left, and a caret inside that margin lands the surface on `panX = 0` —
    // the start of the line — so a reader who had dragged along a long line was put back there by
    // the next frame that moved the caret, and a second drag started over. A hand on the axis owns
    // it; the caret takes it back by arriving on screen itself, which is the bargain `following`
    // already makes with the live edge.
    var pannedAway = false
        private set

    fun chaseCursor(wanted: Float?) {
        panX = panX.coerceIn(minPanX, 0f)
        if (wanted == null) {
            pannedAway = false
        } else if (!pannedAway) {
            panX = wanted
        }
    }

    // The desk's double-click, and the two things it has to remember between the two presses:
    // when the last one landed and where. A second press inside the window and the slop of the
    // first is the double, and the word under it is what a double-click selects.
    var lastClickUptime = 0L
    var lastClickPos: Offset? = null
    var clicks = 0

    // Pan and scroll are distances across the surface, not across the viewport, so a change of
    // cell size has to carry them or the viewport lands on a different row than the one being read.
    private fun rescale(target: Float) {
        val applied = if (zoom > 0f) target / zoom else 1f
        panX *= applied
        scrollY *= applied
        zoom = target
    }

    // The default is re-derived until the operator picks a zoom of their own: history and the real
    // geometry both arrive after the first paint, and a zoom taken before them is wrong for good.
    fun adoptDefault(value: Float) {
        if (!chosen) rescale(value)
    }

    fun setZoom(value: Float, presets: ZoomPresets) {
        chosen = true
        rescale(value.coerceIn(presets.minimum, presets.maximum))
    }

    fun pinch(centroidX: Float, centroidY: Float, panDx: Float, panDy: Float, scale: Float) {
        pinching = true
        layerScale *= scale
        layerTx = centroidX + (layerTx - centroidX) * scale + panDx
        layerTy = centroidY + (layerTy - centroidY) * scale + panDy
    }

    // Folding the layer back in: a surface point v lands at v*S + T, and origins are
    // originX = panX and originY = contentBottom - surfaceHeight + scrollY, so
    // panX' = panX*S + Tx and scrollY' = scrollY*S + Ty + contentBottom*(S - 1).
    fun settle(presets: ZoomPresets, contentBottom: Float) {
        if (!pinching) return
        pinching = false
        val scale = layerScale
        val tx = layerTx
        val ty = layerTy
        layerScale = 1f
        layerTx = 0f
        layerTy = 0f
        chosen = true
        val target = (zoom * scale).coerceIn(presets.minimum, presets.maximum)
        val applied = if (zoom > 0f) target / zoom else 1f
        panX = panX * applied + tx
        scrollY = clampScroll(scrollY * applied + ty + contentBottom * (applied - 1f))
        following = atLiveEdge
        zoom = target
    }
}

// A drag that lands on the floor lands exactly on it, because that is where it was clamped.
private const val FOLLOW_SLACK = 0.5f
