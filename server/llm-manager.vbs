Set shell = CreateObject("WScript.Shell")
Set files = CreateObject("Scripting.FileSystemObject")
root = files.GetParentFolderName(WScript.ScriptFullName)
powershell = shell.ExpandEnvironmentStrings("%SystemRoot%") & "\System32\WindowsPowerShell\v1.0\powershell.exe"
command = """" & powershell & """ -NoProfile -ExecutionPolicy Bypass -File """ & root & "\llm-manager.ps1"" -Root """ & root & """"
If WScript.Arguments.Count > 0 Then command = command & " " & WScript.Arguments(0)
shell.Run command, 0, False
