package dev.kampr.shared

import dev.kampr.shared.model.Herd
import dev.kampr.shared.wire.ListenPort
import dev.kampr.shared.wire.ServerMsg
import dev.kampr.shared.wire.Wire
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private fun hello(caps: String) = Wire.decode(
    """{"t":"hello","protocol":1,"node_id":"01JNODE","node_name":"comingclean","build":"0.1.178",
       "role":"full","caps":$caps,"security":{}}""",
) as ServerMsg.Hello

class ForwardWireTest {
    @Test
    fun aNodeSaysInItsGreetingThatItServesForwardsAndSilenceMeansItDoesNot() {
        assertTrue(hello("""{"forward":true}""").caps.forward)
        assertFalse(hello("""{"manage":true}""").caps.forward)
    }

    @Test
    fun aMachineCarriesItsAddressesAndTheProgramsListeningOnIt() {
        val herd = Wire.decode(
            """{"t":"herd","nodes":[
                {"id":"01JA","name":"threnody","addrs":["192.168.1.6","fd00::6"],
                 "ports":[{"port":5173,"pid":4242,"command":"vite"},{"port":8080}]},
                {"id":"01JB","name":"haymaker"}],
               "panes":[{"id":"01JA/w1:p1","node_id":"01JA","ports":[5173]},{"id":"01JB/w1:p1","node_id":"01JB"}]}""",
        ) as ServerMsg.Herd
        val (threnody, haymaker) = herd.nodes
        assertEquals(listOf("192.168.1.6", "fd00::6"), threnody.addrs)
        assertEquals(listOf(ListenPort(5173, 4242, "vite"), ListenPort(8080)), threnody.ports)
        assertEquals(emptyList(), haymaker.addrs)
        assertEquals(emptyList(), haymaker.ports)
        assertEquals(listOf(5173), herd.panes[0].ports)
        assertEquals(emptyList(), herd.panes[1].ports)
    }

    @Test
    fun aPatchThatChangesAMachineBringsItsPortsWithIt() {
        val start = Herd(nodes = (Wire.decode("""{"t":"herd","nodes":[{"id":"01JA","name":"threnody"}],"panes":[]}""") as ServerMsg.Herd).nodes, known = true)
        val patch = Wire.decode(
            """{"t":"herd.patch","changed":{"nodes":[{"id":"01JA","name":"threnody","ports":[{"port":3000,"command":"node"}]}],
               "panes":[{"id":"01JA/w1:p1","node_id":"01JA","ports":[3000]}]}}""",
        ) as ServerMsg.HerdPatch
        val next = start.applyPatch(patch)
        assertEquals(listOf(ListenPort(3000, command = "node")), next.nodes.single().ports)
        assertEquals(listOf(3000), next.panes.single().ports)
    }
}
