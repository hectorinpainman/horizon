/* Level 2: a window with GDI drawing, a DIB section, child controls, a
   timer, mouse and keyboard input, and a message box. Prints a trace. */
#include <stdio.h>
#include <windows.h>

static int ticks;
static HWND label;

static void paint(HWND h) {
    PAINTSTRUCT ps;
    HDC dc = BeginPaint(h, &ps);
    RECT r = {10, 10, 110, 60};
    HBRUSH red = CreateSolidBrush(RGB(255, 0, 0));
    FillRect(dc, &r, red);
    DeleteObject(red);
    HBRUSH blue = CreateSolidBrush(RGB(0, 0, 255));
    HGDIOBJ old = SelectObject(dc, blue);
    Ellipse(dc, 130, 10, 230, 60);
    SelectObject(dc, old);
    DeleteObject(blue);
    HPEN green = CreatePen(PS_SOLID, 1, RGB(0, 128, 0));
    old = SelectObject(dc, green);
    MoveToEx(dc, 10, 80, NULL);
    LineTo(dc, 250, 80);
    SelectObject(dc, old);
    DeleteObject(green);
    SetBkMode(dc, TRANSPARENT);
    TextOutA(dc, 10, 90, "Hello, level 2!", 15);

    /* a 32-bit DIB section filled by the program, copied with BitBlt */
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 40;
    bi.bmiHeader.biHeight = -40;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    void *bits;
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &bits, NULL, 0);
    unsigned *px = bits;
    for (int y = 0; y < 40; y++)
        for (int x = 0; x < 40; x++) px[y * 40 + x] = (x * 6) << 16 | (y * 6) << 8 | 0x80;
    HDC mem = CreateCompatibleDC(dc);
    HGDIOBJ oldbmp = SelectObject(mem, bmp);
    BitBlt(dc, 260, 10, 40, 40, mem, 0, 0, SRCCOPY);
    SelectObject(mem, oldbmp);
    DeleteDC(mem);
    DeleteObject(bmp);
    EndPaint(h, &ps);
    printf("WM_PAINT\n");
}

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    switch (m) {
    case WM_CREATE:
        printf("WM_CREATE\n");
        CreateWindowA("BUTTON", "Click me", WS_CHILD | WS_VISIBLE, 20, 120, 100, 30, h, (HMENU)101, NULL, NULL);
        label = CreateWindowA("STATIC", "Ticks: 0", WS_CHILD | WS_VISIBLE, 140, 125, 150, 20, h, (HMENU)102, NULL, NULL);
        SetTimer(h, 1, 100, NULL);
        return 0;
    case WM_SIZE:
        printf("WM_SIZE %dx%d\n", LOWORD(l), HIWORD(l));
        return 0;
    case WM_PAINT:
        paint(h);
        return 0;
    case WM_TIMER: {
        char b[32];
        sprintf(b, "Ticks: %d", ++ticks);
        SetWindowTextA(label, b);
        if (ticks == 5) {
            KillTimer(h, 1);
            printf("timer done\n");
        }
        return 0;
    }
    case WM_COMMAND:
        if (LOWORD(w) == 101) {
            printf("button clicked\n");
            int r = MessageBoxA(h, "You clicked the button", "HORIZON", MB_OK);
            printf("message box returned %d\n", r);
            PostMessageA(h, WM_CLOSE, 0, 0);
        }
        return 0;
    case WM_LBUTTONDOWN:
        printf("click at %d,%d\n", (short)LOWORD(l), (short)HIWORD(l));
        return 0;
    case WM_KEYDOWN:
        printf("key %d\n", (int)w);
        return 0;
    case WM_CHAR:
        printf("char %c\n", (char)w);
        return 0;
    case WM_DESTROY:
        printf("WM_DESTROY\n");
        PostQuitMessage(7);
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

int main(void) {
    HINSTANCE inst = GetModuleHandleA(NULL);
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = inst;
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    wc.lpszClassName = "HorizonTest";
    RegisterClassA(&wc);
    HWND h = CreateWindowExA(0, "HorizonTest", "Level 2 test", WS_OVERLAPPEDWINDOW, 100, 50, 320, 240, NULL, NULL, inst, NULL);
    ShowWindow(h, SW_SHOW);
    UpdateWindow(h);
    MSG msg;
    while (GetMessageA(&msg, NULL, 0, 0)) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    printf("exit %d\n", (int)msg.wParam);
    return (int)msg.wParam;
}
