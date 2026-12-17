use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

const CONVEX_DIR: &str = "convex";
const OUTPUT_FILE: &str = "convex_functions.rs";

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let convex_dir = manifest_dir.join(CONVEX_DIR);

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", convex_dir.display());

    // cargo-chef's dependency-only stage builds a skeleton without the Convex sources;
    // the crate's real build always has them and fails to compile without the constants.
    let functions = if convex_dir.is_dir() {
        let mut files = Vec::new();
        collect_sources(&convex_dir, &mut files);
        files.sort();
        ConvexModules::parse(&convex_dir, &files)
    } else {
        println!(
            "cargo:warning=[app-database] {} not found; generating no Convex function constants",
            convex_dir.display()
        );
        ConvexModules::default()
    };

    fs::write(out_dir.join(OUTPUT_FILE), functions.render())
        .expect("write generated Convex function constants");
}

fn collect_sources(dir: &Path, files: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("read entry in {}: {e}", dir.display()))
            .path();

        let name = path
            .file_name()
            .and_then(|x| x.to_str())
            .unwrap_or_default();
        if path.is_dir() {
            if name != "_generated" && name != "node_modules" {
                collect_sources(&path, files);
            }
        } else if path.extension().is_some_and(|ext| ext == "ts")
            && !name.ends_with(".d.ts")
            && name != "convex.config.ts"
        {
            files.push(path);
        }
    }
}

#[derive(Clone, Copy)]
enum FunctionKind {
    Query,
    Mutation,
}

impl FunctionKind {
    const fn marker(self) -> &'static str {
        match self {
            Self::Query => "Query",
            Self::Mutation => "Mutation",
        }
    }
}

enum Builder {
    Public(FunctionKind),
    NotClientCallable,
}

impl Builder {
    // Builder names are matched by the identifier the export calls, so a file-local
    // wrapper (`const mutation = customMutation(...)`) counts as what it is named.
    // `custom*` calls build new builders, not functions.
    fn from_identifier(name: &str) -> Option<Self> {
        match name {
            "query" => Some(Self::Public(FunctionKind::Query)),
            "mutation" => Some(Self::Public(FunctionKind::Mutation)),
            "internalQuery" | "internalMutation" | "internalAction" | "customQuery"
            | "customMutation" | "customAction" => Some(Self::NotClientCallable),
            _ => None,
        }
    }
}

struct ConvexFunction {
    const_name: String,
    path: String,
    kind: FunctionKind,
}

#[derive(Default)]
struct ConvexModules {
    functions: Vec<ConvexFunction>,
    children: BTreeMap<String, Self>,
}

impl ConvexModules {
    fn parse(convex_dir: &Path, files: &[PathBuf]) -> Self {
        let mut root = Self::default();
        for file in files {
            let module_path = file
                .strip_prefix(convex_dir)
                .expect("source is under the Convex dir")
                .with_extension("")
                .to_string_lossy()
                .replace('\\', "/");
            let source =
                fs::read_to_string(file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()));

            let module = module_path.split('/').fold(&mut root, |node, segment| {
                node.children.entry(snake_case(segment)).or_default()
            });

            for (line_no, line) in source.lines().enumerate() {
                let Some(ExportedCall { name, builder }) = ExportedCall::parse(line) else {
                    continue;
                };
                match Builder::from_identifier(builder) {
                    Some(Builder::Public(kind)) => module.functions.push(ConvexFunction {
                        const_name: snake_case(name).to_uppercase(),
                        path: format!("{module_path}:{name}"),
                        kind,
                    }),
                    Some(Builder::NotClientCallable) => {}
                    None => panic!(
                        "{}:{}: `export const {name} = {builder}(...)` uses a builder build.rs \
                         doesn't know; add `{builder}` to `Builder::from_identifier`",
                        file.display(),
                        line_no + 1,
                    ),
                }
            }
        }
        root
    }

    fn is_empty(&self) -> bool {
        self.functions.is_empty() && self.children.values().all(Self::is_empty)
    }

    fn render(&self) -> String {
        let mut out = String::new();
        self.render_into(&mut out, 0);
        out
    }

    fn render_into(&self, out: &mut String, depth: usize) {
        let indent = "    ".repeat(depth);
        let markers = self
            .functions
            .iter()
            .map(|f| f.kind.marker())
            .collect::<BTreeSet<_>>();
        if !markers.is_empty() {
            let markers = markers.into_iter().collect::<Vec<_>>().join(", ");
            writeln!(
                out,
                "{indent}use crate::api::request::{{ConvexFn, {markers}}};"
            )
            .expect("write to String");
        }
        for function in &self.functions {
            writeln!(
                out,
                "{indent}pub const {}: ConvexFn<{}> = ConvexFn::new({:?});",
                function.const_name,
                function.kind.marker(),
                function.path,
            )
            .expect("write to String");
        }
        for (name, child) in &self.children {
            if child.is_empty() {
                continue;
            }
            writeln!(out, "{indent}pub mod {name} {{").expect("write to String");
            child.render_into(out, depth + 1);
            writeln!(out, "{indent}}}").expect("write to String");
        }
    }
}

struct ExportedCall<'a> {
    name: &'a str,
    builder: &'a str,
}

impl<'a> ExportedCall<'a> {
    // Matches `export const <name> = <builder>(`; prettier keeps each export on one line.
    fn parse(line: &'a str) -> Option<Self> {
        let rest = line.strip_prefix("export const ")?;
        let (name, rest) = rest.split_once(" = ")?;
        let (builder, _) = rest.split_once('(')?;
        let is_ident =
            |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        (is_ident(name) && is_ident(builder)).then_some(Self { name, builder })
    }
}

fn snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}
