package facade.framework

import com.google.gson.JsonObject
import facade.shared.Words
import java.lang.reflect.Proxy
import java.util.Locale
import java.util.concurrent.CompletableFuture

/** Keeps every request until the test answers it, in any order. */
internal class FakeService {
    class Request(val name: String, val args: List<Any?>) {
        val reply = CompletableFuture<Any?>()
    }

    val requests = mutableListOf<Request>()
    val calls = Proxy.newProxyInstance(Daemon::class.java.classLoader, arrayOf(Daemon::class.java)) { _, method, args ->
        Request(method.name, args.orEmpty().toList()).also(requests::add).reply
    } as Daemon

    fun last(name: String) = requests.last { it.name == name }
}

/** Answers on the test's thread. Without a service it fails at once, like a connection that did not come back in time. */
internal class FakeLink<C>(override var current: C?) : Link<C> {
    override fun <T> ask(request: (C) -> CompletableFuture<T>, failed: (Failure) -> Unit, repeat: Boolean, done: (T) -> Unit) {
        val calls = current ?: return failed(Failure("Reconnecting…", "not_sent"))
        request(calls).whenComplete { data, error ->
            if (error != null) failed(error.failure(Words(Locale.ENGLISH))) else if (current === calls) done(data)
        }
    }
}

/** An answer that says no. Any other exception stands for a connection that closed before the answer. */
internal fun refusal(message: String, reason: String = "internal", details: JsonObject = obj()) =
    Refusal(obj("message" to message, "data" to obj("reason" to reason, "details" to details)))

/** An agent as the service reports it, so that every test also reads the wire format. */
internal fun agent(id: String, path: String = "/src", machine: String = "local", vararg more: Pair<String, Any?>) =
    Decode.agent(obj("reference" to obj("agent_id" to id, "machine_id" to machine), "address" to "$id@$machine",
        "name" to "Nova", "cli" to "claude", "type" to "managed", "process" to "running", "state" to "idle",
        "started_at" to "first", "cwd" to path, "args" to listOf("private"), *more))
