/* Uses engine.dll from its folder, reads data/level.txt, loads a plugin at
   run time and looks around the usual Windows places. */
#include <stdio.h>
#include <windows.h>
#include <shlobj.h>
__declspec(dllimport) int engine_ready(void);
__declspec(dllimport) int engine_add(int, int);
int main(int argc, char **argv) {
    printf("started as %s\n", argv[0]);
    printf("engine ready %d, 2+3=%d\n", engine_ready(), engine_add(2, 3));
    FILE *f = fopen("data\\level.txt", "r");
    char line[64] = "missing\n", path[MAX_PATH];
    if (f) { fgets(line, sizeof line, f); fclose(f); }
    printf("level: %s", line);
    GetModuleFileNameA(NULL, path, MAX_PATH);
    printf("exe: %s\n", path);
    HMODULE p = LoadLibraryA("plugins\\bonus.dll");
    int (*bonus)(void) = p ? (int (*)(void))GetProcAddress(p, "bonus") : NULL;
    printf("plugin: %d\n", bonus ? bonus() : -1);
    printf("missing dll: %s\n", LoadLibraryA("nothere.dll") ? "loaded?" : "not found");
    /* outside the folder: husk directories and files */
    SHGetFolderPathA(NULL, CSIDL_APPDATA, NULL, 0, path);
    strcat(path, "\\MyGame");
    CreateDirectoryA(path, NULL);
    strcat(path, "\\save.dat");
    f = fopen(path, "w"); fputs("progress", f); fclose(f);
    printf("save exists: %d\n", GetFileAttributesA(path) != INVALID_FILE_ATTRIBUTES);
    printf("win.ini: %d, fonts dir: %d\n", GetFileAttributesA("C:\\Windows\\win.ini") == FILE_ATTRIBUTE_NORMAL, GetFileAttributesA("C:\\Windows\\Fonts") == FILE_ATTRIBUTE_DIRECTORY);
    WIN32_FIND_DATAA fd; int n = 0;
    HANDLE h = FindFirstFileA("data\\*.txt", &fd);
    if (h != INVALID_HANDLE_VALUE) { do n++; while (FindNextFileA(h, &fd)); FindClose(h); }
    printf("found %d data file(s), last %s\n", n, fd.cFileName);
    return 0;
}
