@echo off
rem vice-runtime : lancement en un clic. Mets le chemin de TON dump dans VICE_GAME (une fois) :
rem   setx VICE_GAME "D:\dump\game_scarlett_master.exe"
rem Journal : %LOCALAPPDATA%\victory\logs\victory-nvidia-<date-heure>.log
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0vice-play.ps1"
pause
