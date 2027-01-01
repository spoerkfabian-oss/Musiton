//! `musiton-mcp`: the Model Context Protocol server as its own small console program, so
//! AI apps (Claude Desktop, Claude Code) can start it on any system and see its messages.
//! It talks to the running Musiton, which must have "Allow an AI assistant to edit the
//! song" turned on. `musiton --mcp` does the same.
//!
//! With words behind it it runs a single tool instead (`musiton-mcp help`).

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    if words.is_empty() {
        musiton_app::mcp::run();
    }
    musiton_app::mcp::run_cli(&words);
}
