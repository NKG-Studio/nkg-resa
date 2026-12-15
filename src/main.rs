#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod desktop;
mod library;
mod mcp;
mod model;
mod pictures;

use clap::{Parser, Subcommand};
use directories::BaseDirs;
use library::Library;
use std::{error::Error, io, path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(version, about)]
struct Options {
    /// 素材库目录，默认使用系统的本地应用数据目录
    #[arg(long, global = true, env = "NKG_RESA_DATA_DIR", value_name = "DIR")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Operation>,
}

#[derive(Subcommand)]
enum Operation {
    /// 通过标准输入输出提供本地 MCP 工具
    Mcp,
    /// 搜索素材文字、分类、标签与画布，输出 JSON
    Search {
        /// 多个关键词用空格隔开
        #[arg(allow_hyphen_values = true)]
        query: String,
    },
    /// 输出全部条目和本地文件路径（JSON）
    Export,
}

fn main() -> ExitCode {
    let parsed = Options::try_parse();
    #[cfg(windows)]
    if !matches!(
        &parsed,
        Ok(Options {
            command: None | Some(Operation::Mcp),
            ..
        })
    ) {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // A GUI executable has no console of its own. Keep inherited redirected handles.
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    let options = parsed.unwrap_or_else(|e| e.exit());
    let graphical = options.command.is_none();
    if let Err(error) = run(options) {
        if graphical {
            rfd::MessageDialog::new()
                .set_title("NKG Resa")
                .set_level(rfd::MessageLevel::Error)
                .set_description(error.to_string())
                .show();
        } else {
            eprintln!("nkg-resa: {error}");
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(options: Options) -> Result<(), Box<dyn Error>> {
    let root = match options.data_dir {
        Some(path) => std::path::absolute(path)?,
        None => BaseDirs::new()
            .ok_or("无法定位系统数据目录，请使用 --data-dir 指定素材库")?
            .data_local_dir()
            .join("nkg-resa"),
    };
    let library = Library::open(root.clone())?;
    if let Some(command) = options.command {
        let query = match command {
            Operation::Search { query } => query,
            Operation::Export => String::new(),
            Operation::Mcp => return Ok(mcp::serve(library)?),
        };
        library.write_json(&query, io::stdout().lock())?;
    } else {
        desktop::launch(library, root)?;
    }
    Ok(())
}
