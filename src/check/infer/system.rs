//! Checking files and the `os` and `sys` modules.

use super::*;
use crate::check::text_methods::{Arg, TextMethod};

impl<'a> Checker<'a> {
    pub(super) fn check_file_method_call(
        &mut self,
        call_id: NodeId,
        method: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        for a in args {
            self.check_expr(&a.value, None, false);
        }
        let ret = match method {
            "read" | "readline" => {
                if !args.is_empty() {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` takes no arguments", method),
                        span,
                    ));
                }
                Type::Str
            }
            "readlines" => {
                if !args.is_empty() {
                    self.diags.push(Diagnostic::new("`readlines` takes no arguments", span));
                }
                Type::List(Box::new(Type::Str))
            }
            "write" => {
                if args.len() != 1 {
                    self.diags.push(Diagnostic::new("`write` expects 1 `str` argument", span));
                } else {
                    let t = self.typed.node_types.get(&args[0].value.id).cloned().unwrap_or(Type::Unknown);
                    if t != Type::Str && t != Type::Unknown {
                        self.diags.push(Diagnostic::new(
                            format!("`write` expects `str`, not `{}`", t.display()),
                            args[0].span,
                        ));
                    }
                }
                Type::Int
            }
            "close" | "flush" => {
                if !args.is_empty() {
                    self.diags.push(Diagnostic::new(format!("`{}` takes no arguments", method), span));
                }
                Type::None
            }
            "fileno" => {
                if !args.is_empty() {
                    self.diags.push(Diagnostic::new("`fileno` takes no arguments", span));
                }
                Type::Int
            }
            other => {
                self.diags.push(
                    Diagnostic::new(format!("`File` has no method `{}`", other), span)
                        .with_help(format!("supported File methods: {}", FILE_METHODS.join(", "))),
                );
                return Type::Unknown;
            }
        };
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::FileMethod(method.to_string()),
                arg_map: (0..args.len()).map(Some).collect(),
            },
        );
        ret
    }

    /// Checks a method of a file that was opened with a mode such as `"rb"`.
    pub(super) fn check_binary_file_call(&mut self, call_id: NodeId, method: &str, args: &[CallArg], span: Span) -> Type {
        let (params, ret): (&'static [_], fn() -> Type) = match method {
            "read" => (&[("", Arg::IntOrNone, Some("None"))], || Type::Bytes),
            "readline" => (&[], || Type::Bytes),
            "readlines" => (&[], || Type::List(Box::new(Type::Bytes))),
            "write" => (&[("", Arg::Bytes, None)], || Type::Int),
            "tell" | "fileno" => (&[], || Type::Int),
            "seek" => (&[("", Arg::Int, None), ("", Arg::Int, Some("0"))], || Type::Int),
            "close" | "flush" => (&[], || Type::None),
            _ => {
                args.iter().for_each(|a| {
                    self.check_expr(&a.value, None, false);
                });
                let message = format!("a binary file has no method `{}`", method);
                self.diags.push(Diagnostic::new(message, span).with_help(format!("supported methods: {}", BINARY_FILE_METHODS.join(", "))));
                return Type::Unknown;
            }
        };
        let spec = TextMethod { params, ret };
        let kind = CallKind::FileMethod(format!("{}{}", BINARY, method));
        self.check_table_call(call_id, method, kind, &spec, args, span)
    }

    /// Type-check positional arguments of a module function against `params`.
    pub(super) fn check_module_args(&mut self, func: &str, args: &[CallArg], params: &[Type]) {
        for (i, a) in args.iter().enumerate() {
            if a.name.is_some() {
                self.diags.push(Diagnostic::new(
                    format!("`{}` doesn't take keyword arguments", func),
                    a.span,
                ));
            }
            let want = params.get(i);
            let got = self.check_expr(&a.value, want, false);
            let got = self.store.deep_resolve(&got);
            if let Some(want) = want {
                if got != Type::Unknown && self.store.unify(want, &got).is_err() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "`{}` expects `{}`, not `{}`",
                            func,
                            want.display(),
                            got.display()
                        ),
                        a.span,
                    ));
                }
            }
        }
    }

    pub(super) fn check_os_call(
        &mut self,
        call_id: NodeId,
        func: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        // `os.getenv`'s default may be `str`, `None` or `str | None`.
        let has_default = func == "getenv" && args.len() == 2;
        let str_args = if has_default { &args[..1] } else { args };
        self.check_module_args(&format!("os.{}", func), str_args, &[Type::Str, Type::Str]);
        let ret = match func {
            "getenv" => {
                if args.len() == 1 {
                    Type::Optional(Box::new(Type::Str))
                } else if args.len() == 2 {
                    let opt_str = Type::Optional(Box::new(Type::Str));
                    let dt = self.check_expr(&args[1].value, None, false);
                    let dt = self.store.deep_resolve(&dt);
                    if dt == Type::None || dt == opt_str {
                        opt_str
                    } else {
                        if dt != Type::Str && dt != Type::Unknown {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "`os.getenv` default must be `str` or `None`, not `{}`",
                                    dt.display()
                                ),
                                args[1].span,
                            ));
                        }
                        Type::Str
                    }
                } else {
                    self.diags.push(Diagnostic::new("`os.getenv` expects 1 or 2 arguments", span));
                    Type::Optional(Box::new(Type::Str))
                }
            }
            "exists" => {
                if args.len() != 1 {
                    self.diags.push(Diagnostic::new("`os.exists` expects 1 argument", span));
                }
                Type::Bool
            }
            "read_text" => {
                if args.len() != 1 {
                    self.diags.push(Diagnostic::new("`os.read_text` expects 1 argument", span));
                }
                Type::Str
            }
            "write_text" => {
                if args.len() != 2 {
                    self.diags.push(Diagnostic::new("`os.write_text` expects 2 arguments", span));
                }
                Type::None
            }
            "remove" => {
                if args.len() != 1 {
                    self.diags.push(Diagnostic::new("`os.remove` expects 1 argument", span));
                }
                Type::None
            }
            "listdir" => {
                if args.len() > 1 {
                    self.diags.push(Diagnostic::new("`os.listdir` expects 0 or 1 argument", span));
                }
                Type::List(Box::new(Type::Str))
            }
            other => {
                self.diags.push(
                    Diagnostic::new(format!("`os` has no function `{}`", other), span)
                        .with_help(format!("supported os functions: {}", OS_FUNCTIONS.join(", "))),
                );
                return Type::Unknown;
            }
        };
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::OsFn(func.to_string()),
                arg_map: (0..args.len()).map(Some).collect(),
            },
        );
        ret
    }

    pub(super) fn check_sys_call(
        &mut self,
        call_id: NodeId,
        func: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        // `sys.exit("no such file")` shows the text.
        let ty = args.first().map(|a| self.check_expr(&a.value, None, false));
        let is_text = ty.is_some_and(|t| matches!(self.store.deep_resolve(&t), Type::Str | Type::None));
        self.check_module_args(&format!("sys.{}", func), args, if is_text { &[] } else { &[Type::Int] });
        let ret = match func {
            "exit" => {
                if args.len() > 1 {
                    self.diags.push(Diagnostic::new("`sys.exit` expects 0 or 1 argument", span));
                }
                Type::None
            }
            other => {
                self.diags.push(
                    Diagnostic::new(format!("`sys` has no function `{}`", other), span)
                        .with_help(format!("supported sys functions: {}", SYS_FUNCTIONS.join(", "))),
                );
                return Type::Unknown;
            }
        };
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::SysFn(func.to_string()),
                arg_map: (0..args.len()).map(Some).collect(),
            },
        );
        ret
    }
}
