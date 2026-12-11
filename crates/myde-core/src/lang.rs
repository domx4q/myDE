//! Languages (Spec 11.2): one table entry per language with file names, comments, words and the
//! lexer rules. C is always built in; every other language is a Cargo feature `lang-<id>`.

use std::fmt;
use std::path::Path;

/// How the lexer reads a language beyond its word lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// `#include`, `#define` … at line start (C, C++).
    pub preproc: bool,
    /// `'x'` is a character or string; off in Rust, where `'a` is mostly a lifetime.
    pub single_quote: bool,
    /// `"…"` may continue on the next line (Rust, Shell, Python triple quotes aside).
    pub multiline_double: bool,
    /// `"""…"""` and `'''…'''` (Python).
    pub triple_quotes: bool,
    /// `` `…` `` spanning lines (Go raw strings, JS template literals, Markdown code aside).
    pub backtick: bool,
    /// `r"…"`, `r#"…"#`, `br"…"` (Rust).
    pub raw_strings: bool,
    /// `'a` lifetimes and `'x'` chars told apart (Rust).
    pub lifetimes: bool,
    /// `#[…]` / `#![…]` attributes (Rust).
    pub hash_attributes: bool,
    /// `@name` decorators and annotations (Python, Java, TypeScript).
    pub at_annotations: bool,
    /// `name!` macros (Rust).
    pub bang_macros: bool,
    /// The line comment needs a word boundary before it (Shell: `a#b`, `$#` are no comments).
    pub comment_after_space: bool,
    /// `$name`, `${…}`, `$(…)`, `$@` … are variables (Shell, Makefile).
    pub dollar_vars: bool,
    /// Keywords and types match in any case (SQL: `select` is `SELECT`); the lists hold them in
    /// upper case.
    pub case_insensitive: bool,
    /// `\` is an ordinary character inside `'…'` (Shell, SQL, TOML, YAML).
    pub raw_single: bool,
    /// Shell quoting: `'…'` spans lines, `\'` outside is no quote, `<<EOF` documents, `$(…)` is code.
    pub shell_quotes: bool,
    /// `/…/` regular expressions, `` \` `` inside `` `…` `` (JavaScript, TypeScript).
    pub js_literals: bool,
}

const C_RULES: Rules = Rules {
    preproc: true,
    single_quote: true,
    multiline_double: false,
    triple_quotes: false,
    backtick: false,
    raw_strings: false,
    lifetimes: false,
    hash_attributes: false,
    at_annotations: false,
    bang_macros: false,
    comment_after_space: false,
    dollar_vars: false,
    case_insensitive: false,
    raw_single: false,
    shell_quotes: false,
    js_literals: false,
};

/// Lexers with their own reading; `Code` uses `Rules`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    Plain,
    Code,
    Markdown,
    /// Keys before `=` (TOML) or `:` (YAML, JSON keys are strings).
    Data,
    /// Makefile: targets before `:`, variables before `=`.
    Make,
}

pub struct LangDef {
    /// Short id; also the language server's `languageId`.
    pub id: &'static str,
    pub name: &'static str,
    /// Cargo feature that builds it in (`None`: always).
    pub feature: Option<&'static str>,
    pub extensions: &'static [&'static str],
    pub filenames: &'static [&'static str],
    /// Names in Markdown code blocks (```rust) besides `id`.
    pub aliases: &'static [&'static str],
    /// Interpreters in a `#!` line that mean this language.
    pub shebangs: &'static [&'static str],
    pub line_comment: Option<&'static str>,
    pub block_comment: Option<(&'static str, &'static str)>,
    pub keywords: &'static [&'static str],
    pub types: &'static [&'static str],
    /// Words that start a definition whose name follows (symbol scanner without a server).
    pub definitions: &'static [&'static str],
    pub syntax: Syntax,
    pub rules: Rules,
    /// Enter after a line ending in `:` indents (Python).
    pub indent_after_colon: bool,
    /// Default language server command (`[lsp.<id>] command` replaces it; C: `[lsp] command`).
    pub server: &'static [&'static str],
    /// The default server may run code of the opened project (build scripts, `node_modules`,
    /// Gradle, plugins or interpreters named in project files): it starts only once `[lsp.<id>]`
    /// names it. Only clangd (C, C++) starts on its own.
    pub server_runs_code: bool,
    /// Default formatter: reads the text on stdin, writes it formatted to stdout; `{file}` is
    /// replaced by the file path, `{edition}` by the Rust edition of its package (`[format.<id>] command` replaces it; C: clang-format).
    pub formatter: &'static [&'static str],
}

/// A language: a cheap handle to its table entry.
#[derive(Clone, Copy)]
pub struct Lang(&'static LangDef);

impl PartialEq for Lang {
    fn eq(&self, other: &Lang) -> bool {
        self.0.id == other.0.id
    }
}

impl Eq for Lang {}

impl fmt::Debug for Lang {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Lang({})", self.0.id)
    }
}

impl std::ops::Deref for Lang {
    type Target = LangDef;
    fn deref(&self) -> &LangDef {
        self.0
    }
}

static PLAIN_DEF: LangDef = LangDef {
    id: "plaintext",
    name: "Text",
    feature: None,
    extensions: &[],
    filenames: &[],
    aliases: &["text", "txt"],
    shebangs: &[],
    line_comment: None,
    block_comment: None,
    keywords: &[],
    types: &[],
    definitions: &[],
    syntax: Syntax::Plain,
    rules: C_RULES,
    indent_after_colon: false,
    server: &[],
    server_runs_code: false,
    formatter: &[],
};

const C_KEYWORDS: &[&str] = &[
    "auto",
    "break",
    "case",
    "const",
    "continue",
    "default",
    "do",
    "else",
    "enum",
    "extern",
    "for",
    "goto",
    "if",
    "inline",
    "register",
    "restrict",
    "return",
    "sizeof",
    "static",
    "struct",
    "switch",
    "typedef",
    "union",
    "volatile",
    "while",
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Generic",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
    "alignas",
    "alignof",
    "constexpr",
    "false",
    "nullptr",
    "static_assert",
    "thread_local",
    "true",
    "typeof",
    "NULL",
    "EOF",
];

const C_TYPES: &[&str] = &[
    "void",
    "char",
    "short",
    "int",
    "long",
    "float",
    "double",
    "signed",
    "unsigned",
    "bool",
    "_Bool",
    "_Complex",
    "size_t",
    "ssize_t",
    "ptrdiff_t",
    "intptr_t",
    "uintptr_t",
    "int8_t",
    "int16_t",
    "int32_t",
    "int64_t",
    "uint8_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "FILE",
];

static C_DEF: LangDef = LangDef {
    id: "c",
    name: "C",
    feature: None,
    extensions: &["c", "h"],
    filenames: &[],
    aliases: &["h"],
    shebangs: &[],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    keywords: C_KEYWORDS,
    types: C_TYPES,
    definitions: &[],
    syntax: Syntax::Code,
    rules: C_RULES,
    indent_after_colon: false,
    server: &["clangd"],
    server_runs_code: false,
    formatter: &[],
};

#[cfg(feature = "lang-cpp")]
static CPP_DEF: LangDef = LangDef {
    id: "cpp",
    name: "C++",
    feature: Some("lang-cpp"),
    extensions: &["cpp", "cc", "cxx", "c++", "hpp", "hh", "hxx", "ipp", "tpp"],
    filenames: &[],
    aliases: &["c++", "cxx", "hpp"],
    shebangs: &[],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    keywords: &[
        "auto",
        "break",
        "case",
        "catch",
        "class",
        "concept",
        "const",
        "consteval",
        "constexpr",
        "constinit",
        "const_cast",
        "continue",
        "co_await",
        "co_return",
        "co_yield",
        "decltype",
        "default",
        "delete",
        "do",
        "dynamic_cast",
        "else",
        "enum",
        "explicit",
        "export",
        "extern",
        "false",
        "final",
        "for",
        "friend",
        "goto",
        "if",
        "inline",
        "mutable",
        "namespace",
        "new",
        "noexcept",
        "nullptr",
        "operator",
        "override",
        "private",
        "protected",
        "public",
        "register",
        "reinterpret_cast",
        "requires",
        "return",
        "sizeof",
        "static",
        "static_assert",
        "static_cast",
        "struct",
        "switch",
        "template",
        "this",
        "thread_local",
        "throw",
        "true",
        "try",
        "typedef",
        "typeid",
        "typename",
        "union",
        "using",
        "virtual",
        "volatile",
        "while",
        "NULL",
    ],
    types: &[
        "void", "bool", "char", "char8_t", "char16_t", "char32_t", "wchar_t", "short", "int", "long", "float",
        "double", "signed", "unsigned", "size_t", "int8_t", "int16_t", "int32_t", "int64_t", "uint8_t", "uint16_t",
        "uint32_t", "uint64_t", "string", "vector", "map", "std",
    ],
    definitions: &["class", "struct", "namespace", "enum", "union"],
    syntax: Syntax::Code,
    rules: C_RULES,
    indent_after_colon: false,
    server: &["clangd"],
    server_runs_code: false,
    formatter: &[],
};

#[cfg(feature = "lang-rust")]
static RUST_DEF: LangDef = LangDef {
    id: "rust",
    name: "Rust",
    feature: Some("lang-rust"),
    extensions: &["rs"],
    filenames: &[],
    aliases: &["rs"],
    shebangs: &[],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
        "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self",
        "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while", "yield",
    ],
    types: &[
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64", "bool",
        "char", "str", "String", "Vec", "Option", "Result", "Box", "Some", "None", "Ok", "Err",
    ],
    definitions: &["fn", "struct", "enum", "trait", "mod", "type", "const", "static", "union", "macro_rules!"],
    syntax: Syntax::Code,
    rules: Rules {
        preproc: false,
        single_quote: false,
        multiline_double: true,
        raw_strings: true,
        lifetimes: true,
        hash_attributes: true,
        bang_macros: true,
        ..C_RULES
    },
    indent_after_colon: false,
    server: &["rust-analyzer"],
    server_runs_code: true,
    formatter: &["rustfmt", "--emit", "stdout", "--edition", "{edition}"],
};

#[cfg(feature = "lang-python")]
static PYTHON_DEF: LangDef = LangDef {
    id: "python",
    name: "Python",
    feature: Some("lang-python"),
    extensions: &["py", "pyw", "pyi"],
    filenames: &[],
    aliases: &["py", "python3"],
    shebangs: &["python", "python3"],
    line_comment: Some("#"),
    block_comment: None,
    keywords: &[
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "case", "class", "continue", "def",
        "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda",
        "match", "nonlocal", "not", "or", "pass", "raise", "return", "self", "try", "while", "with", "yield",
    ],
    types: &["int", "float", "str", "bool", "list", "dict", "set", "tuple", "bytes", "object", "complex"],
    definitions: &["def", "class"],
    syntax: Syntax::Code,
    rules: Rules { preproc: false, triple_quotes: true, at_annotations: true, ..C_RULES },
    indent_after_colon: true,
    server: &["pylsp"],
    server_runs_code: true,
    formatter: &["black", "-q", "-"],
};

#[cfg(feature = "lang-shell")]
static SHELL_DEF: LangDef = LangDef {
    id: "shellscript",
    name: "Shell",
    feature: Some("lang-shell"),
    extensions: &["sh", "bash", "zsh", "ksh"],
    filenames: &[".bashrc", ".bash_profile", ".profile", ".zshrc"],
    aliases: &["sh", "bash", "shell", "zsh", "console"],
    shebangs: &["sh", "bash", "zsh", "ksh", "dash"],
    line_comment: Some("#"),
    block_comment: None,
    keywords: &[
        "if",
        "then",
        "else",
        "elif",
        "fi",
        "case",
        "esac",
        "for",
        "while",
        "until",
        "do",
        "done",
        "in",
        "function",
        "select",
        "time",
        "return",
        "exit",
        "break",
        "continue",
        "local",
        "export",
        "readonly",
        "declare",
        "unset",
        "shift",
        "source",
        "alias",
        "set",
        "echo",
        "printf",
        "read",
        "cd",
        "test",
        "trap",
        "eval",
        "exec",
        "getopts",
        "let",
        "wait",
        "mapfile",
        "readarray",
        "typeset",
        "true",
        "false",
        "coproc",
    ],
    types: &[],
    definitions: &["function"],
    syntax: Syntax::Code,
    rules: Rules {
        preproc: false,
        multiline_double: true,
        comment_after_space: true,
        dollar_vars: true,
        raw_single: true,
        shell_quotes: true,
        ..C_RULES
    },
    indent_after_colon: false,
    server: &["bash-language-server", "start"],
    server_runs_code: true,
    formatter: &["shfmt"],
};

#[cfg(feature = "lang-go")]
static GO_DEF: LangDef = LangDef {
    id: "go",
    name: "Go",
    feature: Some("lang-go"),
    extensions: &["go"],
    filenames: &[],
    aliases: &["golang"],
    shebangs: &[],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    keywords: &[
        "break",
        "case",
        "chan",
        "const",
        "continue",
        "default",
        "defer",
        "else",
        "fallthrough",
        "for",
        "func",
        "go",
        "goto",
        "if",
        "import",
        "interface",
        "map",
        "package",
        "range",
        "return",
        "select",
        "struct",
        "switch",
        "type",
        "var",
        "true",
        "false",
        "nil",
        "iota",
    ],
    types: &[
        "bool",
        "byte",
        "complex64",
        "complex128",
        "error",
        "float32",
        "float64",
        "int",
        "int8",
        "int16",
        "int32",
        "int64",
        "rune",
        "string",
        "uint",
        "uint8",
        "uint16",
        "uint32",
        "uint64",
        "uintptr",
        "any",
    ],
    definitions: &["func", "type"],
    syntax: Syntax::Code,
    rules: Rules { preproc: false, backtick: true, ..C_RULES },
    indent_after_colon: false,
    server: &["gopls"],
    server_runs_code: true,
    formatter: &["gofmt"],
};

#[cfg(feature = "lang-js")]
const JS_KEYWORDS: &[&str] = &[
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "if",
    "import",
    "in",
    "instanceof",
    "let",
    "new",
    "null",
    "of",
    "return",
    "set",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

#[cfg(feature = "lang-js")]
static JS_DEF: LangDef = LangDef {
    id: "javascript",
    name: "JavaScript",
    feature: Some("lang-js"),
    extensions: &["js", "mjs", "cjs", "jsx"],
    filenames: &[],
    aliases: &["js", "jsx", "node"],
    shebangs: &["node"],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    keywords: JS_KEYWORDS,
    types: &["Array", "Object", "String", "Number", "Boolean", "Promise", "Map", "Set", "Error"],
    definitions: &["function", "class"],
    syntax: Syntax::Code,
    rules: Rules { preproc: false, backtick: true, js_literals: true, ..C_RULES },
    indent_after_colon: false,
    server: &["typescript-language-server", "--stdio"],
    server_runs_code: true,
    formatter: &["prettier", "--no-config", "--stdin-filepath", "{file}"],
};

#[cfg(feature = "lang-js")]
static TS_DEF: LangDef = LangDef {
    id: "typescript",
    name: "TypeScript",
    feature: Some("lang-js"),
    extensions: &["ts", "mts", "cts", "tsx"],
    filenames: &[],
    aliases: &["ts", "tsx"],
    shebangs: &[],
    keywords: &[
        "abstract",
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "declare",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "false",
        "finally",
        "for",
        "from",
        "function",
        "if",
        "implements",
        "import",
        "in",
        "instanceof",
        "interface",
        "keyof",
        "let",
        "namespace",
        "new",
        "null",
        "of",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "satisfies",
        "static",
        "super",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "type",
        "typeof",
        "undefined",
        "var",
        "void",
        "while",
        "yield",
    ],
    types: &[
        "string", "number", "boolean", "any", "unknown", "never", "object", "Array", "Promise", "Record", "Map", "Set",
    ],
    definitions: &["function", "class", "interface", "type", "enum"],
    rules: Rules { preproc: false, backtick: true, js_literals: true, at_annotations: true, ..C_RULES },
    ..JS_DEF_BASE
};

/// What JS and TS share (`TS_DEF` overrides the rest).
#[cfg(feature = "lang-js")]
const JS_DEF_BASE: LangDef = LangDef {
    id: "javascript",
    name: "JavaScript",
    feature: Some("lang-js"),
    extensions: &[],
    filenames: &[],
    aliases: &[],
    shebangs: &[],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    keywords: JS_KEYWORDS,
    types: &[],
    definitions: &[],
    syntax: Syntax::Code,
    rules: C_RULES,
    indent_after_colon: false,
    server: &["typescript-language-server", "--stdio"],
    server_runs_code: true,
    formatter: &["prettier", "--no-config", "--stdin-filepath", "{file}"],
};

#[cfg(feature = "lang-java")]
static JAVA_DEF: LangDef = LangDef {
    id: "java",
    name: "Java",
    feature: Some("lang-java"),
    extensions: &["java"],
    filenames: &[],
    aliases: &[],
    shebangs: &[],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    keywords: &[
        "abstract",
        "assert",
        "break",
        "case",
        "catch",
        "class",
        "continue",
        "default",
        "do",
        "else",
        "enum",
        "extends",
        "final",
        "finally",
        "for",
        "if",
        "implements",
        "import",
        "instanceof",
        "interface",
        "native",
        "new",
        "package",
        "permits",
        "private",
        "protected",
        "public",
        "record",
        "return",
        "sealed",
        "static",
        "super",
        "switch",
        "synchronized",
        "this",
        "throw",
        "throws",
        "transient",
        "try",
        "var",
        "volatile",
        "while",
        "yield",
        "true",
        "false",
        "null",
    ],
    types: &[
        "boolean", "byte", "char", "double", "float", "int", "long", "short", "void", "String", "Object", "Integer",
        "Long", "Double", "List", "Map",
    ],
    definitions: &["class", "interface", "enum", "record"],
    syntax: Syntax::Code,
    rules: Rules { preproc: false, triple_quotes: true, at_annotations: true, ..C_RULES },
    indent_after_colon: false,
    server: &["jdtls"],
    server_runs_code: true,
    formatter: &[],
};

#[cfg(feature = "lang-data")]
static MARKDOWN_DEF: LangDef = LangDef {
    id: "markdown",
    name: "Markdown",
    feature: Some("lang-data"),
    extensions: &["md", "markdown"],
    filenames: &[],
    aliases: &["md"],
    shebangs: &[],
    line_comment: None,
    block_comment: Some(("<!--", "-->")),
    keywords: &[],
    types: &[],
    definitions: &[],
    syntax: Syntax::Markdown,
    rules: C_RULES,
    indent_after_colon: false,
    server: &[],
    server_runs_code: false,
    formatter: &["prettier", "--no-config", "--stdin-filepath", "{file}"],
};

#[cfg(feature = "lang-data")]
static TOML_DEF: LangDef = LangDef {
    id: "toml",
    name: "TOML",
    feature: Some("lang-data"),
    extensions: &["toml"],
    filenames: &["Cargo.lock"],
    aliases: &[],
    shebangs: &[],
    line_comment: Some("#"),
    block_comment: None,
    keywords: &["true", "false"],
    types: &[],
    definitions: &[],
    syntax: Syntax::Data,
    rules: Rules { preproc: false, triple_quotes: true, raw_single: true, ..C_RULES },
    indent_after_colon: false,
    server: &[],
    server_runs_code: false,
    formatter: &[],
};

#[cfg(feature = "lang-data")]
static JSON_DEF: LangDef = LangDef {
    id: "json",
    name: "JSON",
    feature: Some("lang-data"),
    extensions: &["json", "jsonc", "json5"],
    filenames: &[],
    aliases: &["jsonc", "json5"],
    shebangs: &[],
    line_comment: Some("//"),
    block_comment: Some(("/*", "*/")),
    keywords: &["true", "false", "null"],
    types: &[],
    definitions: &[],
    syntax: Syntax::Code,
    rules: Rules { preproc: false, single_quote: false, ..C_RULES },
    indent_after_colon: false,
    server: &[],
    server_runs_code: false,
    formatter: &["prettier", "--no-config", "--stdin-filepath", "{file}"],
};

#[cfg(feature = "lang-data")]
static YAML_DEF: LangDef = LangDef {
    id: "yaml",
    name: "YAML",
    feature: Some("lang-data"),
    extensions: &["yaml", "yml"],
    filenames: &[],
    aliases: &["yml"],
    shebangs: &[],
    line_comment: Some("#"),
    block_comment: None,
    keywords: &["true", "false", "null", "yes", "no", "on", "off"],
    types: &[],
    definitions: &[],
    syntax: Syntax::Data,
    rules: Rules { preproc: false, comment_after_space: true, raw_single: true, ..C_RULES },
    indent_after_colon: true,
    server: &[],
    server_runs_code: false,
    formatter: &["prettier", "--no-config", "--stdin-filepath", "{file}"],
};

#[cfg(feature = "lang-data")]
static MAKE_DEF: LangDef = LangDef {
    id: "makefile",
    name: "Makefile",
    feature: Some("lang-data"),
    extensions: &["mk", "mak"],
    filenames: &["Makefile", "makefile", "GNUmakefile"],
    aliases: &["make", "mk"],
    shebangs: &[],
    line_comment: Some("#"),
    block_comment: None,
    keywords: &[
        "ifeq", "ifneq", "ifdef", "ifndef", "else", "endif", "include", "define", "endef", "export", "override",
        "vpath",
    ],
    types: &[],
    definitions: &[],
    syntax: Syntax::Make,
    rules: Rules { preproc: false, single_quote: false, dollar_vars: true, ..C_RULES },
    indent_after_colon: false,
    server: &[],
    server_runs_code: false,
    formatter: &[],
};

#[cfg(feature = "lang-data")]
static CMAKE_DEF: LangDef = LangDef {
    id: "cmake",
    name: "CMake",
    feature: Some("lang-data"),
    extensions: &["cmake"],
    filenames: &["CMakeLists.txt"],
    aliases: &[],
    shebangs: &[],
    line_comment: Some("#"),
    block_comment: None,
    keywords: &[
        "if",
        "elseif",
        "else",
        "endif",
        "foreach",
        "endforeach",
        "while",
        "endwhile",
        "function",
        "endfunction",
        "macro",
        "endmacro",
        "return",
    ],
    types: &[],
    definitions: &["function", "macro"],
    syntax: Syntax::Code,
    rules: Rules { preproc: false, single_quote: false, ..C_RULES },
    indent_after_colon: false,
    server: &[],
    server_runs_code: false,
    formatter: &[],
};

#[cfg(feature = "lang-sql")]
static SQL_DEF: LangDef = LangDef {
    id: "sql",
    name: "SQL",
    feature: Some("lang-sql"),
    extensions: &["sql"],
    filenames: &[],
    aliases: &["sqlite", "sqlite3", "postgresql", "postgres", "psql", "mysql", "mariadb", "plsql", "plpgsql"],
    shebangs: &[],
    line_comment: Some("--"),
    block_comment: Some(("/*", "*/")),
    keywords: &[
        "SELECT",
        "FROM",
        "WHERE",
        "INSERT",
        "INTO",
        "VALUES",
        "UPDATE",
        "SET",
        "DELETE",
        "CREATE",
        "TABLE",
        "VIEW",
        "INDEX",
        "DROP",
        "ALTER",
        "ADD",
        "COLUMN",
        "RENAME",
        "TO",
        "PRIMARY",
        "KEY",
        "FOREIGN",
        "REFERENCES",
        "CONSTRAINT",
        "UNIQUE",
        "NOT",
        "NULL",
        "DEFAULT",
        "CHECK",
        "AUTOINCREMENT",
        "JOIN",
        "INNER",
        "LEFT",
        "RIGHT",
        "FULL",
        "OUTER",
        "CROSS",
        "NATURAL",
        "ON",
        "USING",
        "AS",
        "AND",
        "OR",
        "IN",
        "IS",
        "LIKE",
        "ILIKE",
        "GLOB",
        "BETWEEN",
        "EXISTS",
        "ALL",
        "ANY",
        "SOME",
        "DISTINCT",
        "GROUP",
        "BY",
        "ORDER",
        "HAVING",
        "LIMIT",
        "OFFSET",
        "FETCH",
        "FIRST",
        "NEXT",
        "ROWS",
        "ONLY",
        "UNION",
        "INTERSECT",
        "EXCEPT",
        "CASE",
        "WHEN",
        "THEN",
        "ELSE",
        "END",
        "ASC",
        "DESC",
        "NULLS",
        "LAST",
        "WITH",
        "RECURSIVE",
        "BEGIN",
        "COMMIT",
        "ROLLBACK",
        "SAVEPOINT",
        "TRANSACTION",
        "TRIGGER",
        "FUNCTION",
        "PROCEDURE",
        "RETURNS",
        "RETURN",
        "DECLARE",
        "IF",
        "REPLACE",
        "CASCADE",
        "RESTRICT",
        "GRANT",
        "REVOKE",
        "TRUE",
        "FALSE",
        "OVER",
        "PARTITION",
        "WINDOW",
        "BEFORE",
        "AFTER",
        "INSTEAD",
        "OF",
        "FOR",
        "EACH",
        "ROW",
        "EXECUTE",
        "LANGUAGE",
        "SCHEMA",
        "DATABASE",
        "USE",
        "TEMPORARY",
        "TEMP",
        "EXPLAIN",
        "ANALYZE",
        "VACUUM",
        "PRAGMA",
        "CAST",
        "COLLATE",
        "ESCAPE",
        // PostgreSQL
        "RETURNING",
        "CONFLICT",
        "DO",
        "NOTHING",
        "LATERAL",
        "SIMILAR",
        "GENERATED",
        "ALWAYS",
        "IDENTITY",
        "EXTRACT",
        "SEQUENCE",
        "EXTENSION",
        "OWNER",
        "COPY",
    ],
    types: &[
        "INTEGER",
        "INT",
        "SMALLINT",
        "BIGINT",
        "TINYINT",
        "SERIAL",
        "BIGSERIAL",
        "REAL",
        "FLOAT",
        "DOUBLE",
        "PRECISION",
        "DECIMAL",
        "NUMERIC",
        "CHAR",
        "CHARACTER",
        "VARCHAR",
        "VARYING",
        "TEXT",
        "CLOB",
        "BLOB",
        "BYTEA",
        "BOOLEAN",
        "BOOL",
        "DATE",
        "TIME",
        "TIMESTAMP",
        "DATETIME",
        "INTERVAL",
        "UUID",
        "JSON",
        "JSONB",
        "SMALLSERIAL",
        "TIMESTAMPTZ",
        "MONEY",
        "ARRAY",
    ],
    definitions: &["TABLE", "VIEW", "FUNCTION", "PROCEDURE", "TRIGGER", "INDEX"],
    syntax: Syntax::Code,
    rules: Rules { preproc: false, case_insensitive: true, raw_single: true, ..C_RULES },
    indent_after_colon: false,
    server: &["sqls"],
    server_runs_code: true,
    formatter: &["sqlformat", "--reindent", "--keywords", "upper", "-"],
};

/// Every language feature, built in or not (for `myde --features`): feature, names.
pub const CATALOG: &[(&str, &str)] = &[
    ("lang-cpp", "C++"),
    ("lang-rust", "Rust"),
    ("lang-python", "Python"),
    ("lang-shell", "Shell"),
    ("lang-go", "Go"),
    ("lang-js", "JavaScript, TypeScript"),
    ("lang-java", "Java"),
    ("lang-data", "Markdown, TOML, JSON, YAML, Makefile, CMake"),
    ("lang-sql", "SQL"),
];

/// The language feature is built into this program.
pub fn built(feature: &str) -> bool {
    all().iter().any(|l| l.feature == Some(feature))
}

/// The languages built into this program, C first.
pub fn all() -> Vec<Lang> {
    #[allow(unused_mut)]
    let mut v = vec![Lang::C];
    #[cfg(feature = "lang-cpp")]
    v.push(Lang(&CPP_DEF));
    #[cfg(feature = "lang-rust")]
    v.push(Lang(&RUST_DEF));
    #[cfg(feature = "lang-python")]
    v.push(Lang(&PYTHON_DEF));
    #[cfg(feature = "lang-shell")]
    v.push(Lang(&SHELL_DEF));
    #[cfg(feature = "lang-go")]
    v.push(Lang(&GO_DEF));
    #[cfg(feature = "lang-js")]
    {
        v.push(Lang(&JS_DEF));
        v.push(Lang(&TS_DEF));
    }
    #[cfg(feature = "lang-java")]
    v.push(Lang(&JAVA_DEF));
    #[cfg(feature = "lang-sql")]
    v.push(Lang(&SQL_DEF));
    #[cfg(feature = "lang-data")]
    v.extend([
        Lang(&MARKDOWN_DEF),
        Lang(&TOML_DEF),
        Lang(&JSON_DEF),
        Lang(&YAML_DEF),
        Lang(&MAKE_DEF),
        Lang(&CMAKE_DEF),
    ]);
    v
}

/// `[files] associations` of config.toml: file name or glob → language. A process-wide table
/// because the language of a path is asked in some thirty places (documents, LSP, symbol index,
/// rename), most of them without the configuration at hand; the program sets it once at start.
static ASSOCIATIONS: std::sync::RwLock<Vec<(String, Lang)>> = std::sync::RwLock::new(Vec::new());

/// Takes `pairs` (pattern, language id) as the file associations. Ids that name no built-in
/// language exactly are left out (config.rs reports them).
pub fn set_associations<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) {
    let langs = all();
    let list: Vec<(String, Lang)> = pairs
        .into_iter()
        .filter(|(pattern, _)| !pattern.is_empty() && !pattern.contains('/'))
        .filter_map(|(pattern, id)| langs.iter().find(|l| l.id == id).map(|l| (pattern.to_string(), *l)))
        .collect();
    let mut table = ASSOCIATIONS.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    if *table != list {
        *table = list;
    }
}

/// The language `list` gives the file name `name`: an exact name beats a glob, among globs the
/// one with the most plain characters (`*.test.c` over `*.c`); on a tie the first in the list.
pub fn associated(list: &[(String, Lang)], name: &str) -> Option<Lang> {
    let wild = |p: &str| p.contains(['*', '?']);
    if let Some((_, l)) = list.iter().find(|(p, _)| !wild(p) && p == name) {
        return Some(*l);
    }
    let plain = |p: &str| p.chars().filter(|c| !matches!(c, '*' | '?')).count();
    let mut best: Option<(usize, Lang)> = None;
    for (p, l) in list.iter().filter(|(p, _)| wild(p) && glob_match(p, name)) {
        if best.is_none_or(|(n, _)| plain(p) > n) {
            best = Some((plain(p), *l));
        }
    }
    best.map(|(_, l)| l)
}

/// `name` matches `pattern`: `*` any run of characters, `?` one character, the rest literally.
/// Linear backtracking (no recursion), so long patterns cannot blow up.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut i, mut j) = (0, 0);
    // Last `*` seen and the name position it was tried at.
    let mut star: Option<(usize, usize)> = None;
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || (p[i] != '*' && p[i] == n[j])) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            // The `*` takes one more character.
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

impl Lang {
    pub const C: Lang = Lang(&C_DEF);
    pub const PLAIN: Lang = Lang(&PLAIN_DEF);

    /// Comments are allowed in `path` of this language: not in plain JSON, but in JSONC and JSON5
    /// and in the JSON files of tools that read them (`tsconfig*.json`, `jsconfig*.json`, `.vscode/`).
    pub fn comments_in(self, path: &Path) -> bool {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let in_vscode = path.parent().and_then(Path::file_name).is_some_and(|d| d == ".vscode");
        self.id != "json"
            || !name.ends_with(".json")
            || name.starts_with("tsconfig")
            || name.starts_with("jsconfig")
            || in_vscode
    }

    /// By `[files] associations` (`set_associations`), else file name (`Makefile`), else
    /// extension; unknown: `PLAIN`.
    pub fn from_path(path: &Path) -> Lang {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let own = ASSOCIATIONS.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(l) = associated(&own, name).filter(|_| !name.is_empty()) {
            return l;
        }
        drop(own);
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let langs = all();
        langs
            .iter()
            .find(|l| l.filenames.contains(&name))
            .or_else(|| langs.iter().find(|l| !ext.is_empty() && l.extensions.contains(&ext)))
            .copied()
            .unwrap_or(Lang::PLAIN)
    }

    /// Like `from_path`; a file without known name or extension is recognised by its `#!` line.
    pub fn detect(path: &Path, first_line: &str) -> Lang {
        let by_name = Lang::from_path(path);
        if by_name != Lang::PLAIN {
            return by_name;
        }
        let Some(rest) = first_line.strip_prefix("#!") else { return by_name };
        let mut words = rest.split_whitespace();
        let mut prog = words.next().and_then(|p| p.rsplit('/').next()).unwrap_or("");
        if prog == "env" {
            prog = words.find(|w| !w.starts_with('-')).unwrap_or("");
        }
        // python3.12 → python3
        let base = prog.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        all().into_iter().find(|l| l.shebangs.contains(&prog) || l.shebangs.contains(&base)).unwrap_or(by_name)
    }

    /// By the name of a Markdown code block (```rust); `None` when unknown.
    pub fn from_name(name: &str) -> Option<Lang> {
        let n = name.trim().to_ascii_lowercase();
        if n.is_empty() {
            return None;
        }
        all().into_iter().find(|l| l.id == n || l.aliases.contains(&n.as_str()) || l.name.to_ascii_lowercase() == n)
    }

    pub fn line_comment(&self) -> Option<&'static str> {
        self.0.line_comment
    }

    pub fn block_comment(&self) -> Option<(&'static str, &'static str)> {
        self.0.block_comment
    }

    /// Code with brackets to match and pair.
    pub fn is_code(&self) -> bool {
        self.0.syntax != Syntax::Plain
    }

    /// Indents with tabs whatever `use_tabs` says: make only runs recipe lines that start with a
    /// tab, gofmt writes tabs.
    pub fn needs_tabs(&self) -> bool {
        self.0.syntax == Syntax::Make || self.0.id == "go"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_and_plain_as_before() {
        assert_eq!(Lang::from_path(Path::new("a/b.h")), Lang::C);
        assert_eq!(Lang::from_path(Path::new("x.c")), Lang::C);
        assert_eq!(Lang::from_path(Path::new("notes.txt")), Lang::PLAIN);
        assert_eq!(Lang::from_path(Path::new("README")), Lang::PLAIN);
        assert_eq!(Lang::C.line_comment(), Some("//"));
        assert_eq!(Lang::PLAIN.line_comment(), None);
        assert!(!Lang::PLAIN.is_code());
    }

    #[test]
    fn every_language_is_found_by_its_extensions_and_names() {
        for l in all() {
            for e in l.extensions {
                assert_eq!(Lang::from_path(Path::new(&format!("x.{e}"))), l, "{e}");
            }
            for f in l.filenames {
                assert_eq!(Lang::from_path(Path::new(f)), l, "{f}");
            }
            assert_eq!(Lang::from_name(l.id), Some(l));
        }
    }

    #[test]
    fn catalog_lists_every_language_feature() {
        for l in all() {
            if let Some(f) = l.feature {
                assert!(CATALOG.iter().any(|(c, _)| *c == f), "{f}");
            }
        }
    }

    #[cfg(feature = "lang-rust")]
    #[test]
    fn rust_by_extension_and_code_block_name() {
        assert_eq!(Lang::from_path(Path::new("src/main.rs")).id, "rust");
        assert_eq!(Lang::from_name("rs").map(|l| l.id), Some("rust"));
        assert!(built("lang-rust"));
    }

    #[cfg(feature = "lang-python")]
    #[test]
    fn shebang_names_scripts_without_extension() {
        assert_eq!(Lang::detect(Path::new("tool"), "#!/usr/bin/env python3").id, "python");
        assert_eq!(Lang::detect(Path::new("tool"), "#!/usr/bin/python3.12 -u").id, "python");
        assert_eq!(Lang::detect(Path::new("tool"), "hello"), Lang::PLAIN);
        assert_eq!(Lang::detect(Path::new("x.c"), "#!/usr/bin/env python3"), Lang::C, "the name wins");
    }

    #[cfg(feature = "lang-sql")]
    #[test]
    fn sql_words_in_any_case_and_its_tables() {
        use crate::lexer::{LexState, Tok, lex_line};
        let sql = Lang::from_path(Path::new("abfrage.sql"));
        assert_eq!(sql.id, "sql");
        let line = "select Name, count(*) from Kunde -- alle";
        let (spans, _) = lex_line(sql, line, LexState::Normal);
        let tok = |w: &str| {
            let at = line.find(w).unwrap();
            spans.iter().find(|s| s.start == at).map(|s| s.tok)
        };
        assert_eq!(tok("select"), Some(Tok::Keyword));
        assert_eq!(tok("from"), Some(Tok::Keyword));
        assert_eq!(tok("count"), Some(Tok::Function));
        assert_eq!(tok("Kunde"), Some(Tok::Ident));
        assert_eq!(tok("-- alle"), Some(Tok::Comment));
        let (spans, _) = lex_line(sql, "id integer, x VarChar(20)", LexState::Normal);
        assert!(spans.iter().filter(|s| s.tok == Tok::Type).count() == 2);
        let text = "create table if not exists Kunde (id int);\nCREATE VIEW Gross AS SELECT 1;\n\
                    create or replace function f() returns int as $$ select 1 $$;\n";
        let names: Vec<String> = crate::symbols::scan_lang(sql, text).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Kunde", "Gross", "f"]);
    }

    #[cfg(feature = "lang-data")]
    #[test]
    fn build_files_by_name() {
        assert_eq!(Lang::from_path(Path::new("Makefile")).id, "makefile");
        assert_eq!(Lang::from_path(Path::new("CMakeLists.txt")).id, "cmake");
    }

    #[test]
    fn globs_match_whole_names() {
        assert!(glob_match("*.inc", "a.inc") && glob_match("*.inc", ".inc") && glob_match("*", ""));
        assert!(glob_match("a?c", "abc") && glob_match("a?c", "aäc") && !glob_match("a?c", "ac"));
        assert!(glob_match("*.test.*", "x.test.c") && glob_match("**a*", "bab"));
        assert!(!glob_match("*.inc", "a.inc.bak") && !glob_match("*.INC", "a.inc") && !glob_match("", "a"));
        assert!(glob_match("Jenkinsfile", "Jenkinsfile") && !glob_match("Jenkinsfile", "Jenkinsfile2"));
        // Many stars against a long name that fails at the end: stays fast.
        let (p, n) = ("*a".repeat(500) + "b", "a".repeat(5000));
        let t = std::time::Instant::now();
        assert!(!glob_match(&p, &n));
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn exact_names_beat_globs_and_longer_globs_beat_shorter() {
        let list = vec![
            ("*".to_string(), Lang::PLAIN),
            ("*.inc".to_string(), Lang::C),
            ("*.test.inc".to_string(), Lang::PLAIN),
            ("special.inc".to_string(), Lang::PLAIN),
            ("x?.inc".to_string(), Lang::PLAIN),
        ];
        assert_eq!(associated(&list, "a.inc"), Some(Lang::C));
        assert_eq!(associated(&list, "b.test.inc"), Some(Lang::PLAIN));
        assert_eq!(associated(&list, "special.inc"), Some(Lang::PLAIN));
        // `x?.inc` (5 plain chars) over `*.inc` (4).
        assert_eq!(associated(&list, "xy.inc"), Some(Lang::PLAIN));
        assert_eq!(associated(&list[1..], "a.c"), None);
        assert_eq!(associated(&[], "a.inc"), None);
        // On a tie the first pattern wins.
        let tie = vec![("a*".to_string(), Lang::C), ("*a".to_string(), Lang::PLAIN)];
        assert_eq!(associated(&tie, "aa"), Some(Lang::C));
    }
}
