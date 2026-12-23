#[derive(Debug, PartialEq, Eq)]
pub struct Lang {
    pub name: &'static str,
    pub(super) aliases: &'static str,
    pub(super) keywords: &'static [&'static str],
    pub(super) constants: &'static str,
    pub(super) comment: &'static [&'static str],
    pub(super) block: Option<(&'static str, &'static str)>,
    pub(super) quotes: &'static str,
    /// Delimiters of a string that may run over several lines.
    pub(super) long: &'static [&'static str],
    pub(super) chars: bool,
    pub(super) meta: Option<char>,
}

const C: Lang = Lang {
    name: "",
    aliases: "",
    keywords: &[],
    constants: TRUTHS,
    comment: &["//"],
    block: Some(("/*", "*/")),
    quotes: "\"'`",
    long: &[],
    chars: false,
    meta: None,
};
const HASH: &[&str] = &["#"];
const TRIPLE: &[&str] = &["\"\"\""];
const TICK: &[&str] = &["`"];

const CLIKE: &str = "as async await break case catch class const continue crate default defer do dyn else enum export \
    extends extern fn for from fun func function go if impl implements import in interface let loop \
    match mod module move mut package private protected pub public return self static struct super \
    switch trait try type typeof union unsafe use val var void where while with yield object companion \
    override suspend data sealed internal operator inline reified vararg lateinit init when is out";
const PY: &str = "and as assert async await break class continue def del elif else except finally for from global \
    if import in is lambda nonlocal not or pass raise return try while with yield match case";
const SH: &str = "if then else elif fi for while until do done case esac function select in return exit export \
    local readonly set unset shift source trap eval exec test time coproc declare";
const SQL: &str = "select from where group by having order limit offset insert into values update set delete \
    create table index view drop alter add column primary key foreign references join left right \
    inner outer on as distinct union all and or not null is between like exists with returning \
    SELECT FROM WHERE GROUP BY HAVING ORDER LIMIT OFFSET INSERT INTO VALUES UPDATE SET DELETE \
    CREATE TABLE INDEX VIEW DROP ALTER ADD COLUMN PRIMARY KEY FOREIGN REFERENCES JOIN LEFT RIGHT \
    INNER OUTER ON AS DISTINCT UNION ALL AND OR NOT NULL IS BETWEEN LIKE EXISTS WITH RETURNING";
const RUBY: &str = "alias and begin break case class def defined do else elsif end ensure for if in module next not \
    or redo rescue retry return self super then undef unless until when while yield require attr_reader \
    attr_writer attr_accessor private protected public lambda proc";
const PHP: &str = "echo elseif endif endforeach endwhile foreach global include namespace new require require_once \
    isset unset array";
const CSHARP: &str = "abstract base bool byte char checked decimal delegate double event explicit fixed float foreach goto \
    implicit int is lock long namespace new null object params readonly ref sbyte sealed short sizeof stackalloc \
    string uint ulong unchecked ushort using virtual volatile get set value var partial record init nameof";
const SCALA: &str = "def lazy implicit given using then new forSome abstract final case extension derives";
const LUA: &str =
    "and break do else elseif end for function goto if in local not or repeat return then until while";
const DOCKERFILE: &str = "FROM AS RUN CMD LABEL EXPOSE ENV ADD COPY ENTRYPOINT VOLUME USER WORKDIR ARG ONBUILD STOPSIGNAL \
    HEALTHCHECK SHELL";
const MAKE: &str = "ifeq ifneq ifdef ifndef endif define endef include override export unexport vpath";
const PROTO: &str = "syntax edition package import option message enum service rpc returns repeated optional required oneof \
    map reserved stream extend extensions public weak double float int32 int64 uint32 uint64 sint32 sint64 \
    fixed32 fixed64 sfixed32 sfixed64 bool string bytes";
const TRUTHS: &str = "true false null nil None True False undefined Some Ok Err";

/// An alias is a file extension, a fence tag or a whole file name, all looked up in one place.
static LANGS: &[Lang] = &[
    Lang {
        name: "rust",
        aliases: "rs",
        keywords: &[CLIKE],
        meta: Some('#'),
        quotes: "\"'",
        chars: true,
        ..C
    },
    Lang {
        name: "kotlin",
        aliases: "kt kts gradle groovy",
        keywords: &[CLIKE],
        meta: Some('@'),
        long: TRIPLE,
        ..C
    },
    Lang {
        name: "java",
        aliases: "",
        keywords: &[CLIKE],
        meta: Some('@'),
        long: TRIPLE,
        ..C
    },
    Lang {
        name: "swift",
        aliases: "",
        keywords: &[CLIKE],
        meta: Some('@'),
        long: TRIPLE,
        ..C
    },
    Lang {
        name: "go",
        aliases: "golang",
        keywords: &[CLIKE],
        long: TICK,
        ..C
    },
    Lang {
        name: "c",
        aliases: "h",
        keywords: &[CLIKE],
        meta: Some('#'),
        ..C
    },
    Lang {
        name: "cpp",
        aliases: "c++ cc cxx hpp hh hxx",
        keywords: &[CLIKE],
        meta: Some('#'),
        ..C
    },
    Lang {
        name: "csharp",
        aliases: "cs c#",
        keywords: &[CLIKE, CSHARP],
        meta: Some('#'),
        ..C
    },
    Lang {
        name: "scala",
        aliases: "sc sbt",
        keywords: &[CLIKE, SCALA],
        meta: Some('@'),
        long: TRIPLE,
        ..C
    },
    Lang {
        name: "ts",
        aliases: "typescript mts cts",
        keywords: &[CLIKE],
        long: TICK,
        ..C
    },
    Lang {
        name: "tsx",
        aliases: "",
        keywords: &[CLIKE],
        long: TICK,
        ..C
    },
    Lang {
        name: "js",
        aliases: "javascript mjs cjs",
        keywords: &[CLIKE],
        long: TICK,
        ..C
    },
    Lang {
        name: "jsx",
        aliases: "",
        keywords: &[CLIKE],
        long: TICK,
        ..C
    },
    Lang {
        name: "php",
        aliases: "",
        keywords: &[CLIKE, PHP],
        comment: &["//", "#"],
        quotes: "\"'",
        meta: Some('$'),
        ..C
    },
    Lang {
        name: "json",
        aliases: "jsonl ndjson geojson webmanifest",
        keywords: &[],
        comment: &[],
        block: None,
        quotes: "\"",
        ..C
    },
    Lang {
        name: "jsonc",
        aliases: "json5",
        keywords: &[],
        quotes: "\"",
        ..C
    },
    Lang {
        name: "python",
        aliases: "py pyi pyw",
        keywords: &[PY],
        comment: HASH,
        block: None,
        meta: Some('@'),
        long: &["\"\"\"", "'''"],
        ..C
    },
    Lang {
        name: "ruby",
        aliases: "rb rake gemspec gemfile rakefile",
        keywords: &[RUBY],
        comment: HASH,
        block: None,
        meta: Some('@'),
        ..C
    },
    Lang {
        name: "lua",
        aliases: "",
        keywords: &[LUA],
        comment: &["--"],
        block: Some(("--[[", "]]")),
        quotes: "\"'",
        ..C
    },
    Lang {
        name: "bash",
        aliases: "sh shell zsh ksh console env bashrc bash_profile bash_aliases profile zshrc zshenv zprofile pkgbuild",
        keywords: &[SH],
        comment: HASH,
        block: None,
        quotes: "\"'",
        meta: Some('$'),
        ..C
    },
    Lang {
        name: "makefile",
        aliases: "make mk mak gnumakefile",
        keywords: &[SH, MAKE],
        comment: HASH,
        block: None,
        quotes: "\"'",
        meta: Some('$'),
        ..C
    },
    Lang {
        name: "dockerfile",
        aliases: "docker containerfile",
        keywords: &[DOCKERFILE],
        comment: HASH,
        block: None,
        quotes: "\"'",
        meta: Some('$'),
        ..C
    },
    Lang {
        name: "yaml",
        aliases: "yml",
        keywords: &["true false null yes no on off"],
        comment: HASH,
        block: None,
        ..C
    },
    Lang {
        name: "toml",
        aliases: "cargo.lock pipfile",
        keywords: &[],
        comment: HASH,
        block: None,
        long: &["\"\"\"", "'''"],
        ..C
    },
    Lang {
        name: "ini",
        aliases: "conf cfg properties gitignore dockerignore gitattributes gitconfig editorconfig npmrc",
        keywords: &[],
        comment: &["#", ";"],
        block: None,
        quotes: "\"'",
        ..C
    },
    Lang {
        name: "sql",
        aliases: "",
        keywords: &[SQL],
        comment: &["--"],
        quotes: "\"'",
        ..C
    },
    Lang {
        name: "proto",
        aliases: "protobuf",
        keywords: &[PROTO],
        quotes: "\"'",
        ..C
    },
    Lang {
        name: "html",
        aliases: "htm xhtml",
        keywords: &[],
        comment: &[],
        block: Some(("<!--", "-->")),
        quotes: "\"'",
        ..C
    },
    Lang {
        name: "xml",
        aliases: "svg xsd xsl plist csproj",
        keywords: &[],
        comment: &[],
        block: Some(("<!--", "-->")),
        quotes: "\"'",
        ..C
    },
    Lang {
        name: "css",
        aliases: "scss less",
        keywords: &[],
        comment: &[],
        quotes: "\"'",
        ..C
    },
];

fn named(name: &str) -> Option<&'static Lang> {
    LANGS.iter().find(|lang| {
        lang.name == name
            || lang
                .aliases
                .split(' ')
                .any(|alias| alias == name && !name.is_empty())
    })
}

/// By a file's whole name (`Makefile`, `Cargo.lock`), else its extension.
pub fn of_name(path: &str) -> Option<&'static Lang> {
    let base = path.rsplit('/').next()?.to_lowercase();
    named(&base).or_else(|| named(base.rsplit_once('.')?.1))
}

/// By a fence's info string.
pub fn of_tag(tag: &str) -> Option<&'static Lang> {
    named(&tag.split_whitespace().next()?.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_its_language_or_none() {
        let table = [
            ("/a/b/main.rs", Some("rust")),
            ("Makefile", Some("makefile")),
            ("Cargo.lock", Some("toml")),
            (".gitignore", Some("ini")),
            ("x/Dockerfile", Some("dockerfile")),
            ("a.KT", Some("kotlin")),
            ("notes.txt", None),
            ("LICENSE", None),
            ("", None),
            ("odd.", None),
        ];
        for (name, lang) in table {
            assert_eq!(of_name(name).map(|l| l.name), lang, "{name}");
        }
        assert_eq!(of_tag("Rust ignore").map(|l| l.name), Some("rust"));
        assert_eq!(of_tag(""), None);
        assert_eq!(of_tag("nonsense"), None);
    }

    #[test]
    fn no_name_means_two_languages() {
        let mut seen = std::collections::HashSet::new();
        for lang in LANGS {
            for name in lang.aliases.split_whitespace().chain([lang.name]) {
                assert!(seen.insert(name), "{name}");
            }
        }
    }
}
