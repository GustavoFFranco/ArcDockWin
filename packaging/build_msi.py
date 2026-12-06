"""Build the per-user x64 MSI with CPython 3.11/3.12 on Windows.
Usage: python packaging/build_msi.py path/to/arcdockwin.exe output.msi
"""
import sys
from pathlib import Path

import msilib as msi
from msilib import schema, sequence

VERSION = "0.5.2"
PRODUCT = "{2577C2D0-A31F-485B-91E6-20024D88A8B6}"
UPGRADE = "{899950C2-A11F-42AE-B232-38AFD772ED75}"
COMPONENT = "{AA92B545-ADFA-4FB5-98B9-9BA33565B642}"


def build(exe, output):
    if not msi.AMD64 or exe.name.lower() != "arcdockwin.exe" or not exe.is_file():
        raise ValueError("Expected an x64 build environment and arcdockwin.exe")
    if output.exists():
        raise FileExistsError(output)
    db = msi.init_database(str(output), schema, "arcdock " + VERSION, PRODUCT, VERSION, "ArcDockWin")
    info = db.GetSummaryInformation(20)
    info.SetProperty(msi.PID_WORDCOUNT, 10)  # compressed, per-user installation
    info.Persist()
    msi.add_data(db, "Property", [("UpgradeCode", UPGRADE), ("ARPNOMODIFY", "1"),
                                   ("SecureCustomProperties", "OLDERPRODUCTS;NEWERPRODUCT")])
    msi.add_data(db, "Upgrade", [(UPGRADE, None, VERSION, None, 0, None, "OLDERPRODUCTS"),
                                 (UPGRADE, VERSION, None, None, 2, None, "NEWERPRODUCT")])
    msi.add_data(db, "LaunchCondition", [("Installed OR NOT NEWERPRODUCT", "Uma versão mais recente já está instalada.")])
    cab = msi.CAB("dock.cab")
    feature = msi.Feature(db, "Dock", "ArcDockWin", None, 1)
    root = msi.Directory(db, cab, None, str(exe.parent), "TARGETDIR", "SourceDir")
    local = msi.Directory(db, cab, root, "", "LocalAppDataFolder", ".")
    programs = msi.Directory(db, cab, local, "", "UserPrograms", "Programs")
    install = msi.Directory(db, cab, programs, "", "INSTALLDIR", "ArcDockWin")
    msi.Directory(db, cab, root, "", "ProgramMenuFolder", ".")
    install.start_component("DockFiles", feature, 0, exe.name, COMPONENT)
    file_id = install.add_file(exe.name, version=VERSION + ".0")
    msi.add_data(db, "Shortcut", [("DockShortcut", "ProgramMenuFolder", "ArcDockWin", "DockFiles",
                                   "[#" + file_id + "]", None, "ArcDockWin", None, None, None, 1, "INSTALLDIR")])
    # Only standard Windows Installer actions. The application owns its roaming profile.
    actions = {"FindRelatedProducts", "LaunchConditions", "CostInitialize", "FileCost", "CostFinalize",
               "InstallValidate", "InstallInitialize", "ProcessComponents", "UnpublishFeatures",
               "RemoveShortcuts", "RemoveFiles", "InstallFiles", "CreateShortcuts", "RegisterUser",
               "RegisterProduct", "PublishFeatures", "PublishProduct", "InstallFinalize"}
    msi.add_data(db, "InstallExecuteSequence",
                 [(name, cond, 50 if name == "FindRelatedProducts" else order)
                  for name, cond, order in sequence.InstallExecuteSequence if name in actions]
                 + [("RemoveExistingProducts", "OLDERPRODUCTS", 1510)])
    msi.add_data(db, "AdminExecuteSequence", sequence.AdminExecuteSequence)
    msi.add_data(db, "AdminUISequence", [r for r in sequence.AdminUISequence if r[2] > 0])
    msi.add_data(db, "InstallUISequence", [r for r in sequence.InstallUISequence
                 if r[0] in {"FindRelatedProducts", "CostInitialize", "FileCost", "CostFinalize", "ExecuteAction"}]
                 + [("Welcome", "NOT Installed", 1100)])
    welcome = msi.Dialog(db, "Welcome", 50, 50, 305, 115, 3, "arcdock " + VERSION, "Install", "Install", "Cancel")
    welcome.text("Info", 14, 12, 275, 55, 3, "Instalar ArcDockWin para este usuário. Feche a dock antiga antes de abrir a nova pelo menu Iniciar. Suas configurações serão preservadas.")
    welcome.pushbutton("Install", 158, 82, 64, 18, 3, "Instalar", "Cancel").event("EndDialog", "Return")
    welcome.pushbutton("Cancel", 228, 82, 63, 18, 3, "Cancelar", "Install").event("EndDialog", "Exit")
    cab.commit(db)
    db.Commit()


if __name__ == "__main__":
    build(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())

