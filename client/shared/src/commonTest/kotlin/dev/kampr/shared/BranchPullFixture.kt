package dev.kampr.shared

internal const val PULL_URL = "https://github.com/megaport/klaxon/pull/228"
internal const val CHECK_URL = "https://github.com/megaport/klaxon/actions/runs/1"

internal const val PULL_ANSWER = """{"at":1798597119,"url":"$PULL_URL","number":228,"title":"Decode traps","author":"SKKapalavai","later":1,
"state":"open","review":"changes","checks":"fail","passed":12,"pending":1,
"failing":[{"name":"test / unit","url":"$CHECK_URL","summary":"3 failed","notes":[{"path":"src/a.rs","line":42,"text":"what it said"},7]}],
"threads":[
{"id":"T1","path":"src/a.rs","line":42,"from":40,"side":"new","resolved":false,"outdated":false,"url":"$PULL_URL#t1","said":[{"who":"sam","bot":false,"when":1798597000,"text":"What the comment says,\nquoted line by line."},{"who":"mo","bot":false,"when":1798597050,"text":"The reply."}]},
{"id":"T2","path":"src/b.rs","side":"new","resolved":false,"outdated":true,"url":"$PULL_URL#t2","said":[{"who":"copilot","bot":true,"when":1798597000,"text":"Consider a map."}]},
{"path":"no id"},
{"id":"T3","path":"src/c.rs","line":7,"side":"new","resolved":true,"url":"$PULL_URL#t3","said":[{"who":"sam","when":1798597000,"text":"Settled long ago."}]}],
"said":[{"who":"sam","bot":false,"when":1798597000,"how":"changes","text":"The review's own words.","url":"$PULL_URL#r1"}],
"more":{"threads":3}}"""
