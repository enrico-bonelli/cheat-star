// Freestanding Windows x86/x64 test child. Exposes one field to its parent over pipes.
typedef unsigned long DWORD;
typedef unsigned long long U64;
typedef __UINTPTR_TYPE__ uintptr_t;
typedef void *HANDLE;
__declspec(dllimport) HANDLE __stdcall GetStdHandle(DWORD);
__declspec(dllimport) int __stdcall WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
__declspec(dllimport) int __stdcall ReadFile(HANDLE, void *, DWORD, DWORD *, void *);
__declspec(dllimport) void __stdcall ExitProcess(DWORD);
__declspec(dllimport) void __stdcall Sleep(DWORD);
__declspec(dllimport) DWORD __stdcall GetCurrentThreadId(void);
__declspec(dllimport) void *__stdcall VirtualAlloc(void *, uintptr_t, DWORD, DWORD);
__declspec(dllimport) int __stdcall VirtualFree(void *, uintptr_t, DWORD);
__declspec(dllimport) int __stdcall QueryPerformanceCounter(U64 *);
__declspec(dllimport) DWORD __stdcall GetTickCount(void);
__declspec(dllimport) U64 __stdcall GetTickCount64(void);
__declspec(dllimport) DWORD __stdcall timeGetTime(void);
__declspec(dllimport) HANDLE __stdcall CreateThread(void *, uintptr_t, DWORD (__stdcall *)(void *), void *, DWORD, DWORD *);

static volatile DWORD score = 40;
static struct { volatile DWORD *volatile pointer; DWORD guard; } root = { &score, 0x12345678 };

__attribute__((noinline, optnone))
static int compute_bonus(int x) {
    volatile int a = x;
    volatile int b = 1;
    return a + b;
}

static void send(U64 word) {
    char text[17];
    DWORD length;
    for (int i = 15; i >= 0; --i) {
        text[i] = "0123456789ABCDEF"[word & 15];
        word >>= 4;
    }
    text[16] = '\n';
    if (!WriteFile(GetStdHandle(-11), text, sizeof text, &length, 0) || length != sizeof text)
        ExitProcess(1);
}
// Games always have threads that wait briefly and continue.
static void *taken[4096];
static volatile DWORD busy, spinning;
static DWORD __stdcall idle(void *unused) {
    for (;;) {
        Sleep(1);
        while (busy) ;
    }
}
static DWORD __stdcall spin(void *unused) {
    U64 now;
    while (spinning) QueryPerformanceCounter(&now);
    return 0;
}
void start(void) {
    char command;
    DWORD length;
    if (!CreateThread(0, 0, idle, 0, 0, 0)) ExitProcess(1);
    send((U64)&score);
    send((U64)&root);
    while (ReadFile(GetStdHandle(-10), &command, 1, &length, 0) && length == 1) {
        if (command == '+') { score += 2; send(score); }
        else if (command == '-') { score -= 2; send(score); }
        else if (command == 'i') { score += 1; send(score); }
        else if (command == 'a') { send((U64)(uintptr_t)&compute_bonus); }
        else if (command == 'p') {
            U64 now = 0;
            if (!QueryPerformanceCounter(&now)) ExitProcess(1);
            send(now);
            send(GetTickCount64());
            send(GetTickCount());
            send(timeGetTime());
        }
        else if (command == 'w') { busy = !busy; send(busy); }
        else if (command == 'm') {
            // Reserve every free address, as a game that needs a lot of memory.
            DWORD total = 0, count = 0;
            for (uintptr_t size = 1 << 24; size >= 1 << 16; size >>= 1)
                while (count < 4096 && (taken[count] = VirtualAlloc(0, size, 0x2000, 1))) {
                    ++count;
                    total += size >> 16;
                }
            send(total);
        }
        else if (command == 'f') {
            DWORD freed = 0;
            while (freed < 4096 && taken[freed] && VirtualFree(taken[freed], 0, 0x8000)) ++freed;
            send(freed);
        }
        else if (command == 'c') {
            spinning = !spinning;
            for (int i = 0; spinning && i < 2; ++i)
                if (!CreateThread(0, 0, spin, 0, 0, 0)) ExitProcess(1);
            send(spinning);
        }
        else if (command == 't') { send((U64)(uintptr_t)&GetCurrentThreadId); }
        else if (command == 'T') { send(GetCurrentThreadId()); }
        else if (command == 'b') { send((U64)(DWORD)compute_bonus(41)); }
        else break;
    }
    ExitProcess(0);
}
