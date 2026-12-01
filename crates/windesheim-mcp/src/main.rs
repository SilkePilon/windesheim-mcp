use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "windesheim-mcp",
    version,
    about = "Windesheim (Ans, Brightspace, mijn.windesheim.nl) for AI agents via MCP"
)]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
