package dev.kampr.shared.util

fun grouped(n: Long): String = n.toString().reversed().chunked(3).joinToString(",").reversed()
