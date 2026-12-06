; TEMPORARY (#595): an installer that also stops the terminal daemon, to show the update check fail.
!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog `taskkill /F /IM mnemo-desktop-ptyd.exe`
!macroend
