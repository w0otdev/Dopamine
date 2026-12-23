use super::catalog::{dword, manual, string, EDGE};
use super::{Group::Ai, Machine, Risk::*, Row};

const PAINT: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Paint";

pub(super) fn append(rows: &mut Vec<Row>, machine: &Machine) {
    let win11 = machine.build >= 22000;
    rows.push(
        Row::new(
            Ai,
            "Disable Recall",
            "Prevent Windows from capturing and analyzing screen snapshots.",
            Moderate,
            "Restart Windows",
            vec![
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                    "DisableAIDataAnalysis",
                    1,
                ),
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                    "AllowRecallEnablement",
                    0,
                ),
                dword(
                    r"HKCU\Software\Policies\Microsoft\Windows\WindowsAI",
                    "DisableAIDataAnalysis",
                    1,
                ),
            ],
        )
        .requires(
            machine.recall && machine.build >= 26100,
            "Recall components are unavailable.",
        ),
    );
    rows.push(
        Row::new(
            Ai,
            "Turn off Click to Do",
            "Disable contextual actions for on-screen content.",
            Safe,
            "",
            vec![
                dword(
                    r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsAI",
                    "DisableClickToDo",
                    1,
                ),
                dword(
                    r"HKCU\Software\Policies\Microsoft\Windows\WindowsAI",
                    "DisableClickToDo",
                    1,
                ),
            ],
        )
        .requires(machine.build >= 26100, "Requires Windows 11 24H2 or later."),
    );
    rows.push(
        Row::new(
            Ai,
            "Disable Windows Copilot",
            "Hide the taskbar button and disable the Copilot shell integration.",
            Safe,
            "Sign out",
            vec![
                dword(
                    r"HKCU\Software\Policies\Microsoft\Windows\WindowsCopilot",
                    "TurnOffWindowsCopilot",
                    1,
                ),
                dword(
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                    "ShowCopilotButton",
                    0,
                ),
                string(
                    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked",
                    "{CB3B0003-8088-4EDE-8769-8B354AB2FF8C}",
                    "",
                ),
            ],
        )
        .requires(win11, "Requires Windows 11."),
    );
    rows.push(Row::new(
        Ai,
        "Start AI Fabric manually",
        "Change the Windows AI Fabric service to on-demand startup.",
        Safe,
        "Restart Windows",
        vec![manual("WSAIFabricSvc")],
    ));
    rows.push(Row::new(
        Ai,
        "Disable AI features in Edge",
        "Limit Copilot, AI search, Compose and generative browser features.",
        Safe,
        "",
        vec![
            dword(EDGE, "CopilotCDPPageContext", 0),
            dword(EDGE, "CopilotPageContext", 0),
            dword(EDGE, "HubsSidebarEnabled", 0),
            dword(EDGE, "Microsoft365CopilotChatIconEnabled", 0),
            dword(EDGE, "EdgeEntraCopilotPageContext", 0),
            dword(EDGE, "EdgeHistoryAISearchEnabled", 0),
            dword(EDGE, "ComposeInlineEnabled", 0),
            dword(EDGE, "GenAILocalFoundationalModelSettings", 1),
            dword(EDGE, "NewTabPageBingChatEnabled", 0),
            dword(EDGE, "AIGenThemesEnabled", 0),
        ],
    ));
    rows.push(
        Row::new(
            Ai,
            "Disable AI tools in Paint",
            "Turn off image generation, generative fill, erase and background removal.",
            Safe,
            "",
            vec![
                dword(PAINT, "DisableCocreator", 1),
                dword(PAINT, "DisableGenerativeFill", 1),
                dword(PAINT, "DisableImageCreator", 1),
                dword(PAINT, "DisableGenerativeErase", 1),
                dword(PAINT, "DisableRemoveBackground", 1),
            ],
        )
        .requires(machine.build >= 22621, "Requires Windows 11 22H2 or later."),
    );
    rows.push(
        Row::new(
            Ai,
            "Disable AI in Notepad",
            "Remove generative writing features in supported versions.",
            Safe,
            "",
            vec![dword(
                r"HKLM\SOFTWARE\Policies\WindowsNotepad",
                "DisableAIFeatures",
                1,
            )],
        )
        .requires(machine.build >= 22621, "Requires Windows 11 22H2 or later."),
    );
}
