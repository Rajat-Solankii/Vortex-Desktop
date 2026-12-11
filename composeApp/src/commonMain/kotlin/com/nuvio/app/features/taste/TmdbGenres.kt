package com.nuvio.app.features.taste

/** TMDB genre ids and names, shared by Discover, Home genre rows, and the taste picker. */
object TmdbGenres {
    val MOVIE: Map<Int, String> = linkedMapOf(
        28 to "Action", 12 to "Adventure", 16 to "Animation", 35 to "Comedy", 80 to "Crime",
        99 to "Documentary", 18 to "Drama", 10751 to "Family", 14 to "Fantasy", 36 to "History",
        27 to "Horror", 10402 to "Music", 9648 to "Mystery", 10749 to "Romance",
        878 to "Science Fiction", 53 to "Thriller", 10752 to "War", 37 to "Western",
    )

    val TV: Map<Int, String> = linkedMapOf(
        10759 to "Action & Adventure", 16 to "Animation", 35 to "Comedy", 80 to "Crime",
        99 to "Documentary", 18 to "Drama", 10751 to "Family", 10762 to "Kids", 9648 to "Mystery",
        10764 to "Reality", 10765 to "Sci-Fi & Fantasy", 10766 to "Soap", 10767 to "Talk",
        10768 to "War & Politics", 37 to "Western",
    )

    val ALL_DISPLAY_GENRES: List<String> = listOf(
        "Action",
        "Adventure",
        "Animation",
        "Comedy",
        "Crime",
        "Documentary",
        "Drama",
        "Family",
        "Fantasy",
        "History",
        "Horror",
        "Music",
        "Mystery",
        "Romance",
        "Sci-Fi",
        "Thriller",
        "War",
        "Western",
    )

    fun forType(type: String): Map<Int, String> =
        if (type.equals("series", ignoreCase = true) || type.equals("tv", ignoreCase = true)) TV else MOVIE

    fun idFor(type: String, name: String): Int? =
        forType(type).entries.firstOrNull { it.value.equals(name, ignoreCase = true) }?.key
            ?: when (name.trim().lowercase()) {
                "sci-fi" -> if (type.equals("series", ignoreCase = true) || type.equals("tv", ignoreCase = true)) 10765 else 878
                "action" -> if (type.equals("series", ignoreCase = true) || type.equals("tv", ignoreCase = true)) 10759 else 28
                "war" -> if (type.equals("series", ignoreCase = true) || type.equals("tv", ignoreCase = true)) 10768 else 10752
                else -> null
            }

    /**
     * Maps TMDB/Taste genre labels to Cinemeta-compatible genre query strings so
     * `v3-cinemeta.strem.io` catalog queries return populated items.
     */
    fun toCinemetaGenre(genre: String): String = when (genre.trim().lowercase()) {
        "science fiction", "sci-fi & fantasy", "sci-fi" -> "Sci-Fi"
        "action & adventure", "action" -> "Action"
        "war & politics", "war" -> "War"
        "kids" -> "Family"
        "reality", "reality-tv" -> "Reality-TV"
        "talk", "talk-show" -> "Talk-Show"
        "soap" -> "Drama"
        "sport", "sports" -> "Sport"
        else -> genre.trim()
    }
}
