@rem Runs inside the virtual PC and leaves the result on the drive it started from.
wpeinit
ping -n 20 127.0.0.1 >nul
sentinal.exe --json --names > X:\diagnosis.json
for %%d in (C D E F G H) do if exist %%d:\sources\boot.wim copy X:\diagnosis.json %%d:\
wpeutil shutdown
ping -n 60 127.0.0.1 >nul
