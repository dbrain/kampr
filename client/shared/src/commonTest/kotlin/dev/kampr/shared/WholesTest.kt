package dev.kampr.shared

import dev.kampr.shared.model.KamprStore
import dev.kampr.shared.wire.Block
import dev.kampr.shared.wire.ClientMsg
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import dev.kampr.shared.wire.cut
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val PANE = "n/w:p"

private const val TURN = """{"id":"t","role":"assistant","blocks":[{"b":"diff","path":"a.json","text":"-one… 9 KB more"},{"b":"md","text":"wor… 1 KB more"}],
    "cut":[{"block":0,"bytes":8,"added":1,"removed":2},{"block":1,"bytes":9,"shown":3}]}"""

private const val PAGE = """{"t":"convo","pane":"$PANE","more":false,"turns":[$TURN]}"""

private const val AGAIN = """{"t":"convo.turn","pane":"$PANE","turns":[$TURN]}"""

class WholesTest {
    private val store = KamprStore()
    private val pane get() = store.pane(PANE)

    private fun tell(json: String) = store.accept(assertNotNull(Wire.decode(json)))

    private fun piece(block: Int, at: Int, text: String, next: Int? = null) {
        store.accept(ServerMsg.ConvoPiece(PANE, null, "t", block, at.toLong(), text, next?.toLong()))
    }

    private fun block(at: Int) = pane.turns.single().blocks[at]

    private fun text(at: Int) = when (val block = block(at)) {
        is Block.Diff -> block.text
        is Block.Md -> block.text
        else -> error("$block")
    }

    @Test
    fun aPatchIsReplacedOnceAllOfItIsHere() {
        tell(PAGE)
        val cut = assertNotNull(block(0).cut)
        assertEquals(listOf<Any?>("t", 0, 8L, 1, 2), listOf(cut.turn, cut.block, cut.bytes, cut.added, cut.removed))
        assertEquals(0, pane.wholes.at(cut))
        piece(0, 0, "-one", next = 4)
        assertEquals("-one… 9 KB more", text(0))
        assertEquals(4, pane.wholes.at(cut))
        piece(0, 0, "-one", next = 4)
        piece(0, 4, "+two")
        assertEquals("-one+two", text(0))
        assertTrue(block(0).cut!!.whole)
    }

    @Test
    fun aMessageGrowsByWhatComes() {
        tell(PAGE)
        assertEquals(3, pane.wholes.at(block(1).cut!!))
        piece(1, 3, "ds ", next = 6)
        assertEquals("words ", text(1))
        piece(1, 6, "end")
        assertEquals("words end", text(1))
        assertTrue(block(1).cut!!.whole)
    }

    @Test
    fun aTurnSentAgainKeepsWhatWasFetchedOfIt() {
        tell(PAGE)
        piece(0, 0, "-one+two")
        piece(1, 3, "ds ", next = 6)
        tell(AGAIN)
        assertEquals("-one+two" to "words ", text(0) to text(1))
        piece(1, 6, "end")
        assertEquals("words end", text(1))
    }

    @Test
    fun aBlockTheNodeNoLongerHasSaysSo() {
        tell(PAGE)
        tell("""{"t":"convo.piece","pane":"$PANE","turn":"t","block":0,"at":0,"text":"","gone":true}""")
        assertTrue(pane.wholes.isLost(block(0).cut!!))
        assertNull(pane.turns.firstOrNull { it.id != "t" })
    }

    @Test
    fun aPartIsAskedForByItsPlace() {
        val asked = Wire.encode(ClientMsg.ConvoWhole(PANE, "s", "t", 1, 6))
        for (field in listOf(""""t":"convo.whole"""", """"sub":"s"""", """"turn":"t"""", """"block":1""", """"at":6""")) {
            assertTrue(field in asked, asked)
        }
    }
}
