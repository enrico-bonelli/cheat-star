// Freestanding Windows x86/x64 test child. Exposes one field to its parent over pipes.
typedef unsigned long DWORD;
typedef unsigned long long U64;
typedef __UINTPTR_TYPE__ uintptr_t;
typedef void *HANDLE;
__declspec(dllimport) HANDLE __stdcall GetStdHandle(DWORD);
__declspec(dllimport) int __stdcall WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
__declspec(dllimport) int __stdcall ReadFile(HANDLE, void *, DWORD, DWORD *, void *);
__declspec(dllimport) void __stdcall ExitProcess(DWORD);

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
void start(void) {
    char command;
    DWORD length;
    send((U64)&score);
    send((U64)&root);
    while (ReadFile(GetStdHandle(-10), &command, 1, &length, 0) && length == 1) {
        if (command == '+') { score += 2; send(score); }
        else if (command == '-') { score -= 2; send(score); }
        else if (command == 'i') { score += 1; send(score); }
        else if (command == 'a') { send((U64)(uintptr_t)&compute_bonus); }
        else if (command == 'b') { send((U64)(DWORD)compute_bonus(41)); }
        else break;
    }
    ExitProcess(0);
}
