mod library;
mod server;

use std::{error::Error, io, path::PathBuf, process::ExitCode};

use clap::{Parser, Subcommand};
use directories::BaseDirs;
use library::Library;

#[derive(Parser)]
#[command(version, about)]
struct Options {
    /// 素材库目录，默认使用系统的本地应用数据目录
    #[arg(long, global = true, env = "NKG_RESA_DATA_DIR", value_name = "DIR")]
    data_dir: Option<PathBuf>,

    /// 仅输出本次访问地址，不打开浏览器
    #[arg(long)]
    no_open: bool,

    #[command(subcommand)]
    command: Option<Operation>,
}

#[derive(Subcommand)]
enum Operation {
    /// 在名称、正文和类型中搜索，输出含本地文件路径的 JSON
    Search {
        /// 多个关键词用空格隔开
        #[arg(allow_hyphen_values = true)]
        query: String,
    },
    /// 向标准输出写入全部条目和本地文件路径（JSON）
    Export,
}

fn main() -> ExitCode {
    match run(Options::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("nkg-resa: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Result<(), Box<dyn Error>> {
    let root = match options.data_dir {
        Some(path) => std::path::absolute(path)?,
        None => BaseDirs::new()
            .ok_or("无法定位系统数据目录，请使用 --data-dir 指定素材库")?
            .data_local_dir()
            .join("nkg-resa"),
    };
    let library = Library::open(root)?;
    if let Some(command) = options.command {
        let query = match command {
            Operation::Search { query } => query,
            Operation::Export => String::new(),
        };
        let mut out = io::BufWriter::new(io::stdout().lock());
        library.write_json(&query, &mut out, true)?;
        io::Write::flush(&mut out)?;
    } else {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(server::serve(library, !options.no_open))?;
    }
    Ok(())
}

fn launch(url: &str) -> io::Result<()> {
    #[cfg(windows)]
    if let Some(browser) = chromium_browser()
        && std::process::Command::new(browser)
            .arg(format!("--app={url}"))
            .spawn()
            .is_ok()
    {
        return Ok(());
    }
    open::that_detached(url)
}

// Honor the user's HTTP association. Never pass a registry command line to a shell.
#[cfg(windows)]
fn chromium_browser() -> Option<PathBuf> {
    use winreg::{RegKey, enums::*};

    let prog_id: String = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice",
        )
        .ok()?
        .get_value("ProgId")
        .ok()?;
    let command: String = RegKey::predef(HKEY_CLASSES_ROOT)
        .open_subkey(format!(r"{prog_id}\shell\open\command"))
        .ok()?
        .get_value("")
        .ok()?;
    let (exe, _) = command.trim_start().strip_prefix('"')?.split_once('"')?;
    let path = PathBuf::from(exe);
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    (path.is_absolute() && matches!(name.as_str(), "chrome.exe" | "msedge.exe" | "brave.exe"))
        .then_some(path)
}
