package facade.framework

import com.google.gson.Gson
import com.google.gson.JsonArray
import com.google.gson.JsonElement
import com.google.gson.JsonObject

// JB-1. JSON stays inside this package. Everything above it works with the typed records.
internal val gson = Gson()
internal fun obj(vararg items: Pair<String, Any?>): JsonObject = JsonObject().apply {
    for ((key, value) in items) if (value != null) add(key, if (value is JsonElement) value else gson.toJsonTree(value))
}
internal fun JsonObject.text(key: String) = get(key)?.takeIf { it.isJsonPrimitive }?.asString.orEmpty()
internal fun JsonObject.child(key: String): JsonObject = get(key) as? JsonObject ?: JsonObject()
internal fun JsonObject.rows(key: String) = (get(key) as? JsonArray).objects()
internal fun JsonArray?.objects() = this?.mapNotNull { it as? JsonObject }.orEmpty()
