//! Task Scheduler COM（Schedule.Service）封装。
//!
//! 相比 `schtasks.exe` + 临时 XML，用 COM 能拿到真实的 HRESULT，
//! 也能直接读出每个任务的目标程序和状态，用于界面列表。

use windows::core::{BSTR, Interface};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, IRegisteredTask, ITaskService, TaskScheduler, TASK_ACTION_EXEC,
    TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN, TASK_RUNLEVEL_HIGHEST,
};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Variant::VARIANT;

/// 原项目的任务名前缀，用于区分我们管理的任务。
pub const PREFIX: &str = "noUAC.";

#[derive(Clone, Debug)]
pub struct TaskInfo {
    pub name: String,
    pub path: String,
    pub arguments: String,
    pub state: i32,
    pub last_result: i32,
}

impl TaskInfo {
    pub fn target_exists(&self) -> bool {
        !self.path.is_empty() && std::path::Path::new(&self.path).exists()
    }

    pub fn state_text(&self) -> &'static str {
        match self.state {
            0 => "未知",
            1 => "已禁用",
            2 => "排队中",
            3 => "运行中",
            4 => "已就绪",
            _ => "其他",
        }
    }
}

pub fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

fn open_service() -> Result<ITaskService, String> {
    unsafe {
        let service: ITaskService =
            CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
                .map_err(|err| format!("创建 TaskService 失败: {err}"))?;
        let empty = VARIANT::default();
        service
            .Connect(&empty, &empty, &empty, &empty)
            .map_err(|err| format!("连接 TaskService 失败: {err}"))?;
        Ok(service)
    }
}

unsafe fn read_action(task: &IRegisteredTask) -> (String, String) {
    let mut path = String::new();
    let mut arguments = String::new();

    if let Ok(definition) = task.Definition() {
        if let Ok(actions) = definition.Actions() {
            if let Ok(action) = actions.get_Item(1) {
                if let Ok(exec) = action.cast::<IExecAction>() {
                    let mut buffer = BSTR::new();
                    if exec.Path(&mut buffer).is_ok() {
                        path = buffer.to_string();
                    }
                    let mut buffer = BSTR::new();
                    if exec.Arguments(&mut buffer).is_ok() {
                        arguments = buffer.to_string();
                    }
                }
            }
        }
    }

    (path, arguments)
}

pub fn list_tasks() -> Result<Vec<TaskInfo>, String> {
    let service = open_service()?;

    unsafe {
        let folder = service
            .GetFolder(&BSTR::from("\\"))
            .map_err(|err| format!("打开任务根目录失败: {err}"))?;
        let tasks = folder
            .GetTasks(0)
            .map_err(|err| format!("枚举任务失败: {err}"))?;
        let count = tasks
            .Count()
            .map_err(|err| format!("读取任务数量失败: {err}"))?;

        let mut result = Vec::new();
        for index in 1..=count {
            let Ok(task) = tasks.get_Item(&VARIANT::from(index)) else {
                continue;
            };
            let name = task.Name().map(|value| value.to_string()).unwrap_or_default();
            if !name.starts_with(PREFIX) {
                continue;
            }

            let (path, arguments) = read_action(&task);

            result.push(TaskInfo {
                name,
                path,
                arguments,
                state: task.State().map(|state| state.0).unwrap_or(-1),
                last_result: task.LastTaskResult().unwrap_or(-1),
            });
        }

        Ok(result)
    }
}

pub fn create_task(
    name: &str,
    path: &str,
    arguments: &str,
    workdir: &str,
) -> Result<(), String> {
    let service = open_service()?;

    unsafe {
        let definition = service
            .NewTask(0)
            .map_err(|err| format!("创建任务定义失败: {err}"))?;

        let principal = definition
            .Principal()
            .map_err(|err| format!("获取 Principal 失败: {err}"))?;
        principal
            .SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)
            .map_err(|err| format!("设置登录类型失败: {err}"))?;
        principal
            .SetRunLevel(TASK_RUNLEVEL_HIGHEST)
            .map_err(|err| format!("设置运行级别失败: {err}"))?;

        let settings = definition
            .Settings()
            .map_err(|err| format!("获取任务设置失败: {err}"))?;
        settings
            .SetDisallowStartIfOnBatteries(VARIANT_BOOL(0))
            .map_err(|err| format!("设置电池策略失败: {err}"))?;
        settings
            .SetStopIfGoingOnBatteries(VARIANT_BOOL(0))
            .map_err(|err| format!("设置电池策略失败: {err}"))?;
        settings
            .SetExecutionTimeLimit(&BSTR::from("PT0S"))
            .map_err(|err| format!("设置执行时限失败: {err}"))?;

        let actions = definition
            .Actions()
            .map_err(|err| format!("获取动作集合失败: {err}"))?;
        let action = actions
            .Create(TASK_ACTION_EXEC)
            .map_err(|err| format!("创建动作失败: {err}"))?;
        let exec: IExecAction = action
            .cast()
            .map_err(|err| format!("转换 Exec 动作失败: {err}"))?;
        exec.SetPath(&BSTR::from(path))
            .map_err(|err| format!("设置程序路径失败: {err}"))?;
        if !arguments.is_empty() {
            exec.SetArguments(&BSTR::from(arguments))
                .map_err(|err| format!("设置参数失败: {err}"))?;
        }
        if !workdir.is_empty() {
            exec.SetWorkingDirectory(&BSTR::from(workdir))
                .map_err(|err| format!("设置工作目录失败: {err}"))?;
        }

        let empty = VARIANT::default();
        let folder = service
            .GetFolder(&BSTR::from("\\"))
            .map_err(|err| format!("打开任务根目录失败: {err}"))?;
        folder
            .RegisterTaskDefinition(
                &BSTR::from(name),
                &definition,
                TASK_CREATE_OR_UPDATE.0,
                &empty,
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )
            .map_err(|err| format!("注册任务失败: {err}"))?;
    }

    Ok(())
}

pub fn delete_task(name: &str) -> Result<(), String> {
    let service = open_service()?;

    unsafe {
        let folder = service
            .GetFolder(&BSTR::from("\\"))
            .map_err(|err| format!("打开任务根目录失败: {err}"))?;
        folder
            .DeleteTask(&BSTR::from(name), 0)
            .map_err(|err| format!("删除任务 {name} 失败: {err}"))?;
    }

    Ok(())
}
