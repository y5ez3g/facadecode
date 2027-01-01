package facade.framework

import com.google.gson.JsonArray
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import facade.shared.Words
import java.io.EOFException
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.channels.Channels
import java.nio.channels.SocketChannel
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.atomic.AtomicLong

/** The service answered with an error. What was asked can still have happened (DAPI-40). */
internal class Refusal(error: JsonObject) : IOException(error.text("message")) {
    private val data = error.child("data")
    val reason = data.text("reason")
    /** How the service lost an agent's record: `expired` or `removed`. */
    val removal = data.child("details").text("record_removal")
    /** DAPI-40. The connection to another machine ended before it answered. */
    val unknown = data.child("details").text("execution") == "outcome_unknown"
    /** What the person can run to repair the cause, such as an SSH sign-in. */
    val command = (data.child("details")["command"] as? JsonArray)?.map { it.asString }.orEmpty()
}

// JB-1, JB-3. Register each watch in the reader before the next frame can reach it.
// A disconnected generation owns its own writer and pending calls. Never replay input.
internal class Framework(private val channel: SocketChannel, words: Words) : AutoCloseable {
    // DEV-18. Both pending calls and terminal watches can display the reason for a lost connection.
    private val disconnected = words.t("Facade Framework disconnected")
    private val silent = words.t("Facade Code did not respond within {0} seconds", HELLO.toString())
    private val writer = Executors.newSingleThreadExecutor(Thread.ofPlatform().daemon().name("Facade writer").factory())
    private val next = AtomicLong()
    private val pending = ConcurrentHashMap<Long, CompletableFuture<JsonObject>>()
    private val admissions = ConcurrentHashMap<Long, CompletableFuture<Unit>>()
    private val watches = ConcurrentHashMap<Long, Watch>()
    val closed = CompletableFuture<Throwable>()
    val active get() = channel.isOpen

    init {
        Thread.ofPlatform().daemon().name("Facade reader").start {
            try {
                val input = Channels.newInputStream(channel).bufferedReader()
                while (true) {
                    val line = input.readLine() ?: throw EOFException(disconnected)
                    receive(JsonParser.parseString(line).asJsonObject)
                }
            } catch (failure: Exception) {
                disconnect(failure)
            }
        }
    }

    /** The machine the service runs on. */
    fun hello(build: String): CompletableFuture<String> =
        request("hello", obj("kind" to "ide", "api_versions" to listOf(1), "build" to build))
            .orTimeout(HELLO, TimeUnit.SECONDS).exceptionally { throw if (it is TimeoutException) IOException(silent) else it }
            .thenApply {
                require(it["api_version"].asInt == 1 && it.text("machine_id").isNotEmpty())
                it.text("machine_id")
            }

    fun call(op: String, args: JsonObject = obj()) = request("call", obj("op" to op, "args" to args))
    fun notify(op: String, args: JsonObject) = send("call", obj("op" to op, "args" to args), null)

    /** Answers a stop once the service has taken it on. From then on it finishes without this connection. */
    fun admit(op: String, args: JsonObject): CompletableFuture<Unit> {
        val admitted = CompletableFuture<Unit>()
        request("call", obj("op" to op, "args" to args), admitted = admitted).whenComplete { _, error ->
            if (error == null) admitted.complete(Unit) else admitted.completeExceptionally(error)
        }
        return admitted
    }

    /** [snapshot] also gets the watch's ID, and the reply that holds the snapshot. */
    class Watch(val snapshot: (Long, JsonObject) -> Unit, val change: (JsonObject) -> Unit, val ended: (Throwable) -> Unit)

    fun watch(topic: String, args: JsonObject, listener: Watch) {
        val response = CompletableFuture<JsonObject>()
        response.whenComplete { result, error ->
            if (error != null) listener.ended(error)
            else {
                val id = result["watch"].asLong
                watches[id] = listener
                listener.snapshot(id, result)
            }
        }
        request("watch", obj("topic" to topic, "args" to args), response)
    }

    fun unwatch(id: Long) {
        watches.remove(id)
        if (active) request("unwatch", obj("watch" to id))
    }

    private fun request(method: String, params: JsonObject, result: CompletableFuture<JsonObject> = CompletableFuture(),
                        admitted: CompletableFuture<Unit>? = null): CompletableFuture<JsonObject> {
        val id = next.incrementAndGet()
        pending[id] = result
        if (admitted != null) {
            admissions[id] = admitted
            result.whenComplete { _, _ -> admissions.remove(id) }
        }
        if (!send(method, params, id)) pending.remove(id)?.completeExceptionally(EOFException(disconnected))
        return result
    }

    private fun send(method: String, params: JsonObject, id: Long?): Boolean {
        if (!active) return false
        return try {
            writer.execute {
                try {
                    val json = obj("jsonrpc" to "2.0", "method" to method, "params" to params, "id" to id)
                    val data = ByteBuffer.wrap((json.toString() + "\n").toByteArray())
                    while (data.hasRemaining()) channel.write(data)
                } catch (failure: Exception) {
                    disconnect(failure)
                }
            }
            true
        } catch (_: RejectedExecutionException) { false }
    }

    private fun receive(frame: JsonObject) {
        val params = frame.child("params")
        when (frame.text("method")) {
            "changed" -> watches[params["watch"].asLong]?.change?.invoke(params.child("change"))
            "watch_ended" -> watches.remove(params["watch"].asLong)?.ended?.invoke(Refusal(params.child("error")))
            "stop_accepted" -> admissions.remove(params["id"].asLong)?.complete(Unit)
            "closing" -> handOver()
            "" -> {
                val result = pending.remove(frame["id"].asLong) ?: return
                if (frame.has("error")) result.completeExceptionally(Refusal(frame.child("error")))
                else result.complete(frame.child("result"))
            }
        }
    }

    // DAPI-42. A newer build is taking over and waits 200 ms for this answer. Send it before closing.
    private fun handOver() {
        if (!send("closing", obj(), null)) return
        try { writer.execute(::close) } catch (_: RejectedExecutionException) { }
    }

    /** Closes the connection. [closed], every pending call and every watch get the reason. */
    fun disconnect(failure: Throwable) {
        if (!closed.complete(failure)) return
        channel.close()
        writer.shutdownNow()
        pending.values.forEach { it.completeExceptionally(failure) }
        pending.clear()
        watches.values.forEach { it.ended(failure) }
        watches.clear()
    }

    override fun close() = disconnect(EOFException(disconnected))

    private companion object {
        /** How many seconds the service has to answer the first request. */
        const val HELLO = 20L
    }
}
