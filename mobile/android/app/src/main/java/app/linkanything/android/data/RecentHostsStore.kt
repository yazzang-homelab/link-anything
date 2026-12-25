package app.linkanything.android.data

import android.content.Context
import android.content.SharedPreferences
import androidx.core.content.edit
import org.json.JSONArray
import org.json.JSONObject

/** A host the user connected to before. Never stores query strings, fragments or tokens. */
data class RecentHost(
    val url: String,
    val name: String,
    val lastUsedMs: Long,
) {
    val target: HostTarget? get() = HostTarget.parseAbsolute(url)
}

/** Small MRU list of recently used hosts, kept in private SharedPreferences (excluded from backup). */
class RecentHostsStore(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun list(): List<RecentHost> {
        val raw = prefs.getString(KEY, null) ?: return emptyList()
        return runCatching {
            val arr = JSONArray(raw)
            (0 until arr.length()).mapNotNull { i ->
                val o = arr.optJSONObject(i) ?: return@mapNotNull null
                val url = o.optString("url").takeIf { it.isNotEmpty() } ?: return@mapNotNull null
                if (HostTarget.parseAbsolute(url) == null) return@mapNotNull null
                RecentHost(url, o.optString("name").ifEmpty { url }, o.optLong("last"))
            }.sortedByDescending { it.lastUsedMs }
        }.getOrDefault(emptyList())
    }

    fun remember(target: HostTarget, name: String?) {
        val key = target.key
        val all = list()
        val previousName = all.firstOrNull { it.target?.key == key }?.name
        val existing = all.filterNot { it.target?.key == key }
        val entry = RecentHost(
            url = target.persistableUrl,
            name = name?.takeIf { it.isNotBlank() } ?: previousName ?: target.hostPort,
            lastUsedMs = System.currentTimeMillis(),
        )
        save(listOf(entry) + existing.take(MAX - 1))
    }

    /** Shows [name] from now on; the place in the list stays. */
    fun rename(target: HostTarget, name: String) {
        save(list().map { if (it.target?.key == target.key) it.copy(name = name) else it })
    }

    /** The same PC is reached at [new] now. */
    fun replace(old: HostTarget, new: HostTarget) {
        val name = list().firstOrNull { it.target?.key == old.key }?.name
        remove(old)
        remember(new, name?.takeIf { it != old.hostPort })
    }

    fun remove(target: HostTarget) {
        save(list().filterNot { it.target?.key == target.key })
    }

    private fun save(items: List<RecentHost>) {
        val arr = JSONArray()
        items.forEach { arr.put(JSONObject().put("url", it.url).put("name", it.name).put("last", it.lastUsedMs)) }
        prefs.edit { putString(KEY, arr.toString()) }
    }

    private companion object {
        const val PREFS = "recent_hosts"
        const val KEY = "hosts"
        const val MAX = 12
    }
}
