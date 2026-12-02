//! tn - the Term package manager.

mod easter;
mod freeze;
mod native;
mod tui;

use termcore::{err, ok};

pub const VERSION: &str = "2.0.0";

const HELP: &str = r#"tn - the Term package manager

Packages (several names: "a;b:install", a,b:install or a b:install):
  tn <pkg>:install      install, with the packages it needs
  tn <pkg>:remove       remove, settings are kept
  tn <pkg>:purge        remove with its settings
  tn <pkg>:upgrade      upgrade
  tn <pkg>:details      show the details
  tn <pkg>:files        list the installed files
  tn <pkg>:freeze       stop its programs and keep the version
  tn <pkg>:unfreeze     undo freeze
  tn <text>:search      search the names and descriptions

Everything (gp = global packages):
  tn gp:update          refresh the package lists
  tn gp:upgrade         update, then upgrade every package
  tn gp:list            list the installed packages
  tn gp:available       list the packages of the repositories
  tn gp:clean           delete the downloaded packages
  tn gp:autoremove      remove packages that are no longer needed

Repositories:
  tn -c list
  tn -c add <link> -l <label> [-k key] [-s suite] [-m component]
  tn -c remove <label>
  tn <label>:activate | tn <label>:non-active
  tn tcp:activate            the community repository
  tn termux-pack:activate    the Termux repository (most programs will not run)

Other:
  tn                    open the interface
  tn doctor             check the installation
  tn -y ...             answer yes to every question
"#;

pub fn run(args: Vec<String>) -> i32 {
    if args.first().map(String::as_str) == Some("easter:run") {
        return easter::run(&args[1..]);
    }

    let mut args = args;
    let count = args.len();
    args.retain(|a| a != "-y" && a != "--yes");
    native::set_yes(args.len() != count);

    let first = match args.first() {
        Some(f) => f.clone(),
        None => return tui::run(),
    };
    match first.as_str() {
        "help" | "-h" | "--help" => {
            print!("{}", HELP);
            return 0;
        }
        "version" | "-V" | "--version" => {
            println!("tn {}", VERSION);
            return 0;
        }
        "doctor" => {
            println!("tn {}", VERSION);
            return native::doctor();
        }
        "-c" | "community" => return native::community(&args[1..]),
        "install" | "remove" | "purge" | "update" | "upgrade" | "search" | "list" | "show" => {
            err("tn uses another syntax: tn <package>:install, tn gp:update, tn <text>:search");
            err("run: tn help");
            return 2;
        }
        _ => {}
    }
    run_spec(&args)
}

fn run_spec(args: &[String]) -> i32 {
    let spec = args.join(" ");
    let (head, action) = match spec.rsplit_once(':') {
        Some((h, a)) => (h.trim().to_string(), a.trim().to_string()),
        None => {
            err("an action is missing, for example: tn bash:install");
            err("run: tn help");
            return 2;
        }
    };

    if action == "search" {
        return native::search(&head);
    }

    let names: Vec<String> = head
        .split(|c: char| c == ';' || c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    if names.is_empty() {
        err("no package name was given");
        return 2;
    }
    if names.len() == 1 && names[0] == "gp" {
        return native::global(&action);
    }

    let mut code = 0;
    match action.as_str() {
        "install" => return native::install(&names),
        "remove" => return native::remove(&names, false),
        "purge" => return native::remove(&names, true),
        "upgrade" => return native::upgrade(&names),
        "activate" | "non-active" => {
            for label in &names {
                let c = native::toggle(label, action == "activate");
                if c != 0 {
                    code = c;
                }
            }
        }
        "details" => {
            for name in &names {
                let c = native::details(name);
                if c != 0 {
                    code = c;
                }
            }
        }
        "files" => {
            for name in &names {
                let c = native::files(name);
                if c != 0 {
                    code = c;
                }
            }
        }
        "freeze" | "unfreeze" => {
            for name in &names {
                let result = if action == "freeze" { freeze::freeze(name) } else { freeze::unfreeze(name) };
                match result {
                    Ok(message) => ok(&message),
                    Err(message) => {
                        err(&message);
                        code = 1;
                    }
                }
            }
        }
        other => {
            err(&format!("unknown action: {}", other));
            err("run: tn help");
            return 2;
        }
    }
    code
}