@echo off
rem Builds dist\StandUp.exe using the C# compiler that ships with Windows.
setlocal enabledelayedexpansion
cd /d "%~dp0"
set CSC=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe
set WPF=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\WPF
rem Short-break pictures: photo.shared.<name>.png for all languages, photo.<language>.<name>.png for the few with words in them
set RES=/resource:i18n\strings.json,strings.json /resource:art\sounds\break-start.wav,sound.break-start.wav /resource:art\sounds\break-end.wav,sound.break-end.wav /resource:art\sounds\long-break-start.wav,sound.long-break-start.wav /resource:art\sounds\long-break-end.wav,sound.long-break-end.wav
for /d %%L in (art\photos\*) do (
    for %%f in (%%L\*.png) do set RES=!RES! /resource:%%f,photo.%%~nxL.%%~nxf
)
rem Long-break pictures, their own set: long.<name>.png. Captions are drawn by the app, from strings.json.
for %%f in (art\long\*.png) do set RES=!RES! /resource:%%f,long.%%~nxf
if not exist dist mkdir dist
"%CSC%" /nologo /optimize+ /target:winexe /out:dist\StandUp.exe /win32manifest:src\app.manifest /win32icon:art\app.ico /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:System.Core.dll /r:System.Web.Extensions.dll /r:System.Xaml.dll /r:"%WPF%\PresentationCore.dll" /r:"%WPF%\WindowsBase.dll" !RES! src\*.cs
exit /b %errorlevel%
