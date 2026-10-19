//! Prototypes of common C library functions: completion and parameter info without clangd
//! (Spec 15.2). Header and the declaration as in the C standard / POSIX.

/// (name, header, declaration).
pub const FUNCTIONS: &[(&str, &str, &str)] = &[
    // stdio.h
    ("printf", "stdio.h", "int printf(const char *format, ...)"),
    ("fprintf", "stdio.h", "int fprintf(FILE *stream, const char *format, ...)"),
    ("sprintf", "stdio.h", "int sprintf(char *str, const char *format, ...)"),
    ("snprintf", "stdio.h", "int snprintf(char *str, size_t size, const char *format, ...)"),
    ("scanf", "stdio.h", "int scanf(const char *format, ...)"),
    ("fscanf", "stdio.h", "int fscanf(FILE *stream, const char *format, ...)"),
    ("sscanf", "stdio.h", "int sscanf(const char *str, const char *format, ...)"),
    ("puts", "stdio.h", "int puts(const char *s)"),
    ("fputs", "stdio.h", "int fputs(const char *s, FILE *stream)"),
    ("putchar", "stdio.h", "int putchar(int c)"),
    ("fputc", "stdio.h", "int fputc(int c, FILE *stream)"),
    ("putc", "stdio.h", "int putc(int c, FILE *stream)"),
    ("getchar", "stdio.h", "int getchar(void)"),
    ("fgetc", "stdio.h", "int fgetc(FILE *stream)"),
    ("getc", "stdio.h", "int getc(FILE *stream)"),
    ("ungetc", "stdio.h", "int ungetc(int c, FILE *stream)"),
    ("fgets", "stdio.h", "char *fgets(char *s, int size, FILE *stream)"),
    ("getline", "stdio.h", "ssize_t getline(char **lineptr, size_t *n, FILE *stream)"),
    ("fopen", "stdio.h", "FILE *fopen(const char *pathname, const char *mode)"),
    ("fclose", "stdio.h", "int fclose(FILE *stream)"),
    ("fflush", "stdio.h", "int fflush(FILE *stream)"),
    ("fread", "stdio.h", "size_t fread(void *ptr, size_t size, size_t nmemb, FILE *stream)"),
    ("fwrite", "stdio.h", "size_t fwrite(const void *ptr, size_t size, size_t nmemb, FILE *stream)"),
    ("fseek", "stdio.h", "int fseek(FILE *stream, long offset, int whence)"),
    ("ftell", "stdio.h", "long ftell(FILE *stream)"),
    ("rewind", "stdio.h", "void rewind(FILE *stream)"),
    ("feof", "stdio.h", "int feof(FILE *stream)"),
    ("ferror", "stdio.h", "int ferror(FILE *stream)"),
    ("perror", "stdio.h", "void perror(const char *s)"),
    ("remove", "stdio.h", "int remove(const char *pathname)"),
    ("rename", "stdio.h", "int rename(const char *oldpath, const char *newpath)"),
    // stdlib.h
    ("malloc", "stdlib.h", "void *malloc(size_t size)"),
    ("calloc", "stdlib.h", "void *calloc(size_t nmemb, size_t size)"),
    ("realloc", "stdlib.h", "void *realloc(void *ptr, size_t size)"),
    ("free", "stdlib.h", "void free(void *ptr)"),
    ("exit", "stdlib.h", "void exit(int status)"),
    ("abort", "stdlib.h", "void abort(void)"),
    ("atexit", "stdlib.h", "int atexit(void (*function)(void))"),
    ("atoi", "stdlib.h", "int atoi(const char *nptr)"),
    ("atol", "stdlib.h", "long atol(const char *nptr)"),
    ("atof", "stdlib.h", "double atof(const char *nptr)"),
    ("strtol", "stdlib.h", "long strtol(const char *nptr, char **endptr, int base)"),
    ("strtoul", "stdlib.h", "unsigned long strtoul(const char *nptr, char **endptr, int base)"),
    ("strtoll", "stdlib.h", "long long strtoll(const char *nptr, char **endptr, int base)"),
    ("strtod", "stdlib.h", "double strtod(const char *nptr, char **endptr)"),
    ("abs", "stdlib.h", "int abs(int j)"),
    ("labs", "stdlib.h", "long labs(long j)"),
    ("rand", "stdlib.h", "int rand(void)"),
    ("srand", "stdlib.h", "void srand(unsigned int seed)"),
    (
        "qsort",
        "stdlib.h",
        "void qsort(void *base, size_t nmemb, size_t size, int (*compar)(const void *, const void *))",
    ),
    (
        "bsearch",
        "stdlib.h",
        "void *bsearch(const void *key, const void *base, size_t nmemb, size_t size, int (*compar)(const void *, const void *))",
    ),
    ("getenv", "stdlib.h", "char *getenv(const char *name)"),
    ("system", "stdlib.h", "int system(const char *command)"),
    // string.h
    ("strlen", "string.h", "size_t strlen(const char *s)"),
    ("strnlen", "string.h", "size_t strnlen(const char *s, size_t maxlen)"),
    ("strcpy", "string.h", "char *strcpy(char *dest, const char *src)"),
    ("strncpy", "string.h", "char *strncpy(char *dest, const char *src, size_t n)"),
    ("strcat", "string.h", "char *strcat(char *dest, const char *src)"),
    ("strncat", "string.h", "char *strncat(char *dest, const char *src, size_t n)"),
    ("strcmp", "string.h", "int strcmp(const char *s1, const char *s2)"),
    ("strncmp", "string.h", "int strncmp(const char *s1, const char *s2, size_t n)"),
    ("strchr", "string.h", "char *strchr(const char *s, int c)"),
    ("strrchr", "string.h", "char *strrchr(const char *s, int c)"),
    ("strstr", "string.h", "char *strstr(const char *haystack, const char *needle)"),
    ("strtok", "string.h", "char *strtok(char *str, const char *delim)"),
    ("strspn", "string.h", "size_t strspn(const char *s, const char *accept)"),
    ("strcspn", "string.h", "size_t strcspn(const char *s, const char *reject)"),
    ("strpbrk", "string.h", "char *strpbrk(const char *s, const char *accept)"),
    ("strdup", "string.h", "char *strdup(const char *s)"),
    ("strerror", "string.h", "char *strerror(int errnum)"),
    ("memcpy", "string.h", "void *memcpy(void *dest, const void *src, size_t n)"),
    ("memmove", "string.h", "void *memmove(void *dest, const void *src, size_t n)"),
    ("memset", "string.h", "void *memset(void *s, int c, size_t n)"),
    ("memcmp", "string.h", "int memcmp(const void *s1, const void *s2, size_t n)"),
    ("memchr", "string.h", "void *memchr(const void *s, int c, size_t n)"),
    // ctype.h
    ("isalpha", "ctype.h", "int isalpha(int c)"),
    ("isdigit", "ctype.h", "int isdigit(int c)"),
    ("isalnum", "ctype.h", "int isalnum(int c)"),
    ("isspace", "ctype.h", "int isspace(int c)"),
    ("isupper", "ctype.h", "int isupper(int c)"),
    ("islower", "ctype.h", "int islower(int c)"),
    ("ispunct", "ctype.h", "int ispunct(int c)"),
    ("isxdigit", "ctype.h", "int isxdigit(int c)"),
    ("isprint", "ctype.h", "int isprint(int c)"),
    ("toupper", "ctype.h", "int toupper(int c)"),
    ("tolower", "ctype.h", "int tolower(int c)"),
    // math.h (link with -lm)
    ("sqrt", "math.h", "double sqrt(double x)"),
    ("pow", "math.h", "double pow(double x, double y)"),
    ("fabs", "math.h", "double fabs(double x)"),
    ("floor", "math.h", "double floor(double x)"),
    ("ceil", "math.h", "double ceil(double x)"),
    ("round", "math.h", "double round(double x)"),
    ("fmod", "math.h", "double fmod(double x, double y)"),
    ("exp", "math.h", "double exp(double x)"),
    ("log", "math.h", "double log(double x)"),
    ("log10", "math.h", "double log10(double x)"),
    ("log2", "math.h", "double log2(double x)"),
    ("sin", "math.h", "double sin(double x)"),
    ("cos", "math.h", "double cos(double x)"),
    ("tan", "math.h", "double tan(double x)"),
    ("atan2", "math.h", "double atan2(double y, double x)"),
    ("hypot", "math.h", "double hypot(double x, double y)"),
    // time.h
    ("time", "time.h", "time_t time(time_t *tloc)"),
    ("clock", "time.h", "clock_t clock(void)"),
    ("difftime", "time.h", "double difftime(time_t time1, time_t time0)"),
    ("localtime", "time.h", "struct tm *localtime(const time_t *timep)"),
    ("strftime", "time.h", "size_t strftime(char *s, size_t max, const char *format, const struct tm *tm)"),
    // assert.h, unistd.h, signal.h, errno
    ("assert", "assert.h", "void assert(scalar expression)"),
    ("sleep", "unistd.h", "unsigned int sleep(unsigned int seconds)"),
    ("usleep", "unistd.h", "int usleep(useconds_t usec)"),
    ("read", "unistd.h", "ssize_t read(int fd, void *buf, size_t count)"),
    ("write", "unistd.h", "ssize_t write(int fd, const void *buf, size_t count)"),
    ("close", "unistd.h", "int close(int fd)"),
    ("fork", "unistd.h", "pid_t fork(void)"),
    ("getpid", "unistd.h", "pid_t getpid(void)"),
    ("open", "fcntl.h", "int open(const char *pathname, int flags, ...)"),
    ("wait", "sys/wait.h", "pid_t wait(int *wstatus)"),
    ("waitpid", "sys/wait.h", "pid_t waitpid(pid_t pid, int *wstatus, int options)"),
    ("signal", "signal.h", "sighandler_t signal(int signum, sighandler_t handler)"),
    (
        "pthread_create",
        "pthread.h",
        "int pthread_create(pthread_t *thread, const pthread_attr_t *attr, void *(*start_routine)(void *), void *arg)",
    ),
    ("pthread_join", "pthread.h", "int pthread_join(pthread_t thread, void **retval)"),
    ("pthread_mutex_lock", "pthread.h", "int pthread_mutex_lock(pthread_mutex_t *mutex)"),
    ("pthread_mutex_unlock", "pthread.h", "int pthread_mutex_unlock(pthread_mutex_t *mutex)"),
];

/// Header and declaration of the library function `name`.
pub fn lookup(name: &str) -> Option<(&'static str, &'static str)> {
    FUNCTIONS.iter().find(|f| f.0 == name).map(|f| (f.1, f.2))
}

/// Char ranges of the parameters in a declaration `ret name(a, b, …)`; commas inside nested
/// parentheses (function pointers) do not split.
pub fn parameter_ranges(decl: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = decl.chars().collect();
    let Some(open) = chars.iter().position(|&c| c == '(') else { return Vec::new() };
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, open + 1);
    for (i, &c) in chars.iter().enumerate().skip(open + 1) {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => {
                let text: String = chars[start..i].iter().collect();
                if !text.trim().is_empty() && text.trim() != "void" {
                    out.push(trimmed(&chars, start, i));
                }
                break;
            }
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(trimmed(&chars, start, i));
                start = i + 1;
            }
            _ => {}
        }
    }
    out
}

/// The innermost call open at the end of `text` (C code before the caret): the function name and
/// the index of the argument being typed. Strings, character constants and comments are skipped.
pub fn open_call(text: &str) -> Option<(String, usize)> {
    let chars: Vec<char> = text.chars().collect();
    // (name before the parenthesis, commas so far); grouping parentheses have an empty name.
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '/' if next == Some('/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if next == Some('*') => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 1;
            }
            '"' | '\'' => {
                i += 1;
                while i < chars.len() && chars[i] != c && chars[i] != '\n' {
                    i += if chars[i] == '\\' { 2 } else { 1 };
                }
            }
            '(' => {
                let mut a = i;
                while a > 0 && chars[a - 1] == ' ' {
                    a -= 1;
                }
                let end = a;
                while a > 0 && (chars[a - 1].is_alphanumeric() || chars[a - 1] == '_') {
                    a -= 1;
                }
                stack.push((chars[a..end].iter().collect(), 0));
            }
            ')' => {
                stack.pop();
            }
            ',' => {
                if let Some(top) = stack.last_mut() {
                    top.1 += 1;
                }
            }
            ';' | '{' | '}' => stack.clear(),
            _ => {}
        }
        i += 1;
    }
    stack.into_iter().rev().find(|(name, _)| !name.is_empty() && !CONTROL.contains(&name.as_str()))
}

/// Keywords followed by parentheses that are no calls.
const CONTROL: &[&str] = &["if", "while", "for", "switch", "return", "sizeof", "_Alignof", "_Generic"];

fn trimmed(chars: &[char], mut a: usize, mut b: usize) -> (usize, usize) {
    while a < b && chars[a].is_whitespace() {
        a += 1;
    }
    while b > a && chars[b - 1].is_whitespace() {
        b -= 1;
    }
    (a, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_match_their_declaration() {
        for (i, f) in FUNCTIONS.iter().enumerate() {
            assert!(FUNCTIONS[..i].iter().all(|g| g.0 != f.0), "{} twice", f.0);
            assert!(f.2.contains(&format!("{}(", f.0)), "{}", f.2);
        }
        assert_eq!(lookup("fgets"), Some(("stdio.h", "char *fgets(char *s, int size, FILE *stream)")));
        assert_eq!(lookup("nix"), None);
    }

    #[test]
    fn the_call_being_typed() {
        assert_eq!(open_call("x = fgets(buf, "), Some(("fgets".into(), 1)));
        assert_eq!(open_call("printf(\"a, (b\", f(1, 2), "), Some(("printf".into(), 2)));
        assert_eq!(open_call("if (strcmp(a, "), Some(("strcmp".into(), 1)));
        assert_eq!(open_call("if ("), None);
        assert_eq!(open_call("f(1); g"), None);
        assert_eq!(open_call("q (a /* , */, ',', "), Some(("q".into(), 2)));
    }

    #[test]
    fn parameters_split_at_top_level_commas() {
        let d = "void qsort(void *base, size_t n, size_t size, int (*cmp)(const void *, const void *))";
        let p: Vec<String> =
            parameter_ranges(d).iter().map(|&(a, b)| d.chars().skip(a).take(b - a).collect()).collect();
        assert_eq!(p, ["void *base", "size_t n", "size_t size", "int (*cmp)(const void *, const void *)"]);
        assert!(parameter_ranges("int getchar(void)").is_empty());
        assert_eq!(parameter_ranges("int f( int a )"), [(7, 12)]);
    }
}
