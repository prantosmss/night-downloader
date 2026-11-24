' Starts the installer without a console window and waits for it to finish.
Option Explicit
Dim shell, folder, command
Set shell = CreateObject("WScript.Shell")
folder = Left(WScript.ScriptFullName, InStrRev(WScript.ScriptFullName, "\"))
command = "powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File """ & folder & "install.ps1"""
shell.Run command, 0, True
