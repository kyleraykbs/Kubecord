// Drags a window by its title bar with a real mouse, as a hand does:
//   drag.exe <part of its title> <pixels below its top>...
// Each time it goes one way and then back. Prints "ok" or "FAULT" for each
// and exits 1 when the window did not come along or changed its size.
//   drag.exe <part of its title> inside <x> <y> <y to>
// drags what is there down inside the window (in pixels of the screen),
// slowly, and lets go where it began.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

static HWND found;

static BOOL CALLBACK each(HWND window, LPARAM part) {
    char title[256];
    if (IsWindowVisible(window) && GetWindowTextA(window, title, sizeof title) && strstr(title, (const char *)part)) {
        found = window;
        return FALSE;
    }
    return TRUE;
}

static void mouse(DWORD what, int x, int y) {
    INPUT input = {INPUT_MOUSE};
    SetCursorPos(x, y);
    input.mi.dwFlags = what;
    SendInput(1, &input, sizeof input);
}

int main(int count, char **args) {
    int faults = 0;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (count < 3) return 2;
    SetProcessDPIAware();
    for (int i = 0; i < 150 && !found; i++) {
        EnumWindows(each, (LPARAM)args[1]);
        if (!found) Sleep(200);
    }
    if (!found) {
        printf("drag: FAULT no window called %s\n", args[1]);
        return 1;
    }
    Sleep(3500);
    if (!strcmp(args[2], "inside") && count == 6) {
        POINT at = {atoi(args[3]), atoi(args[4])};
        int down = atoi(args[5]) - at.y;
        ClientToScreen(found, &at);
        mouse(MOUSEEVENTF_MOVE, at.x, at.y);
        Sleep(300);
        mouse(MOUSEEVENTF_LEFTDOWN, at.x, at.y);
        Sleep(100);
        for (int step = 1; step <= 300; step++) {
            mouse(MOUSEEVENTF_MOVE, at.x, at.y + down * step / 300);
            Sleep(20);
        }
        Sleep(1000);
        mouse(MOUSEEVENTF_MOVE, at.x, at.y);
        Sleep(500);
        mouse(MOUSEEVENTF_LEFTUP, at.x, at.y);
        Sleep(500);
        return 0;
    }
    for (int i = 2; i < count; i++)
        for (int back = 0; back < 2; back++) {
            RECT before, after;
            int dx = back ? -90 : 90, dy = back ? -60 : 60;
            GetWindowRect(found, &before);
            int x = before.left + (before.right - before.left) * (35 + 10 * back) / 100, y = before.top + atoi(args[i]);
            mouse(MOUSEEVENTF_MOVE, x, y);
            Sleep(120);
            char under[256] = "";
            GetWindowTextA(GetAncestor(WindowFromPoint((POINT){x, y}), GA_ROOT), under, sizeof under);
            mouse(MOUSEEVENTF_LEFTDOWN, x, y);
            Sleep(60);
            for (int step = 1; step <= 90; step++) {
                mouse(MOUSEEVENTF_MOVE, x + dx * step / 90, y + dy * step / 90);
                Sleep(8);
            }
            Sleep(120);
            mouse(MOUSEEVENTF_LEFTUP, x + dx, y + dy);
            Sleep(500);
            GetWindowRect(found, &after);
            int mx = after.left - before.left, my = after.top - before.top;
            // The first pixels only tell a drag from a click.
            int moved = abs(mx) >= 60 && abs(my) >= 35 && mx * dx > 0 && my * dy > 0;
            int same = after.right - after.left == before.right - before.left && after.bottom - after.top == before.bottom - before.top;
            printf("drag: %s %s pixels down, asked %d,%d moved %d,%d%s, on \"%s\"\n", moved && same ? "ok" : "FAULT", args[i], dx, dy, mx, my, same ? "" : ", and its size changed", under);
            faults += !(moved && same);
        }
    return faults != 0;
}
