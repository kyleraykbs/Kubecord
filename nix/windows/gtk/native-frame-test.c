/* Checks native-frame.patch with a small GTK window: that Windows takes it
 * for an ordinary window (moves, snaps, maximizes and restores it) and that
 * none of Windows' frame shows. See native-frame-test.sh.
 */
#include <gtk/gtk.h>
#include <gdk/win32/gdkwin32.h>
#include <stdio.h>
#include <windows.h>
#include <windowsx.h>

static int failures;
static GMainContext *context;
static GtkWidget *window, *button;
static HWND hwnd;
static volatile LONG arranged;
static int clicks, ticks, default_width, default_height;
static gint64 last_tick, longest_gap;

#define CHECK(what, ...) do { gboolean ok_ = (what); printf ("%s %s", ok_ ? "ok  " : "FAIL", #what); \
  printf (" " __VA_ARGS__); printf ("\n"); fflush (stdout); failures += !ok_; } while (0)

static void
settle (int ms)
{
  gint64 until = g_get_monotonic_time () + ms * 1000;
  while (g_get_monotonic_time () < until)
    {
      g_main_context_iteration (context, FALSE);
      Sleep (1);
    }
}

static RECT
outer (void)
{
  RECT rect;
  GetWindowRect (hwnd, &rect);
  return rect;
}

static RECT
client (void)
{
  RECT rect;
  GetClientRect (hwnd, &rect);
  MapWindowPoints (hwnd, NULL, (POINT *) &rect, 2);
  return rect;
}

static RECT
work (void)
{
  MONITORINFO info = { sizeof (info) };
  GetMonitorInfo (MonitorFromWindow (hwnd, MONITOR_DEFAULTTONEAREST), &info);
  return info.rcWork;
}

static const char *
text (RECT r)
{
  static char all[8][64];
  static int next;
  char *one = all[next++ % 8];
  sprintf (one, "%ld,%ld %ldx%ld", r.left, r.top, r.right - r.left, r.bottom - r.top);
  return one;
}

static gboolean
same (RECT a, RECT b)
{
  return EqualRect (&a, &b);
}

/* The middle of a widget on the screen, in device pixels */
static POINT
place_of (GtkWidget *widget)
{
  graphene_rect_t bounds;
  double x, y, scale = gdk_surface_get_scale (gtk_native_get_surface (GTK_NATIVE (window)));
  POINT point;

  g_assert (gtk_widget_compute_bounds (widget, window, &bounds));
  gtk_native_get_surface_transform (GTK_NATIVE (window), &x, &y);
  point.x = (x + bounds.origin.x + bounds.size.width / 2) * scale;
  point.y = (y + bounds.origin.y + bounds.size.height / 2) * scale;
  ClientToScreen (hwnd, &point);
  return point;
}

static GtkWidget *
find_class (GtkWidget *widget, const char *name)
{
  if (GTK_IS_BUTTON (widget) && gtk_widget_has_css_class (widget, name))
    return widget;
  for (GtkWidget *child = gtk_widget_get_first_child (widget); child; child = gtk_widget_get_next_sibling (child))
    {
      GtkWidget *found = find_class (child, name);
      if (found)
        return found;
    }
  return NULL;
}

static void
mouse (DWORD flags, POINT to)
{
  INPUT input = { INPUT_MOUSE };
  SetCursorPos (to.x, to.y);
  input.mi.dwFlags = flags;
  SendInput (1, &input, sizeof (input));
}

typedef struct { POINT from; int dx, dy; volatile LONG done; } Drag;

static DWORD WINAPI
drag_thread (void *data)
{
  Drag *drag = data;
  mouse (MOUSEEVENTF_MOVE, drag->from);
  Sleep (50);
  mouse (MOUSEEVENTF_LEFTDOWN, drag->from);
  /* As often as a gaming mouse: Windows' timer never gets a turn */
  for (int step = 1; step <= 600; step++)
    {
      POINT to = { drag->from.x + drag->dx * step / 600, drag->from.y + drag->dy * step / 600 };
      mouse (MOUSEEVENTF_MOVE, to);
      Sleep (1);
    }
  Sleep (100);
  mouse (MOUSEEVENTF_LEFTUP, (POINT) { drag->from.x + drag->dx, drag->from.y + drag->dy });
  InterlockedExchange (&drag->done, 1);
  return 0;
}

static gboolean
tick (gpointer data)
{
  gint64 now = g_get_monotonic_time ();
  if (last_tick)
    longest_gap = MAX (longest_gap, now - last_tick);
  last_tick = now;
  ticks++;
  return G_SOURCE_CONTINUE;
}

static void
drag_by (POINT from, int dx, int dy)
{
  Drag drag = { from, dx, dy, 0 };
  gint64 limit = g_get_monotonic_time () + 20 * G_USEC_PER_SEC;
  ticks = 0;
  last_tick = longest_gap = 0;
  guint timer = g_timeout_add (10, tick, NULL);
  HANDLE thread = CreateThread (NULL, 0, drag_thread, &drag, 0, NULL);
  while (!drag.done && g_get_monotonic_time () < limit)
    g_main_context_iteration (context, FALSE);
  g_source_remove (timer);
  CloseHandle (thread);
  settle (200);
}

static BOOL WINAPI
fake_is_window_arranged (HWND of)
{
  return of == hwnd && arranged;
}

/* Wine never snaps a window: we say when it has */
static gboolean
replace_is_window_arranged (void)
{
  unsigned char *code = (void *) GetProcAddress (GetModuleHandleW (L"user32.dll"), "IsWindowArranged");
  void *target = (void *) fake_is_window_arranged;
  DWORD old;

  if (!code || !VirtualProtect (code, 12, PAGE_EXECUTE_READWRITE, &old))
    return FALSE;
  code[0] = 0x48; code[1] = 0xB8;            /* mov rax, target */
  memcpy (code + 2, &target, 8);
  code[10] = 0xFF; code[11] = 0xE0;          /* jmp rax */
  FlushInstructionCache (GetCurrentProcess (), code, 12);
  return TRUE;
}

static void
clicked (void)
{
  clicks++;
}

static void
open_window (gboolean maximized)
{
  /* Wine's screen has 1024x768 pixels at every scale */
  double scale = GetDpiForSystem () / 96.0;
  default_width = 630 / scale;
  default_height = 420 / scale;
  window = gtk_window_new ();
  gtk_window_set_titlebar (GTK_WINDOW (window), gtk_header_bar_new ());
  gtk_header_bar_set_decoration_layout (GTK_HEADER_BAR (gtk_window_get_titlebar (GTK_WINDOW (window))),
                                        ":maximize");
  /* Narrow enough for half of that screen at 300 % */
  gtk_header_bar_set_title_widget (GTK_HEADER_BAR (gtk_window_get_titlebar (GTK_WINDOW (window))), gtk_label_new (NULL));
  button = gtk_button_new_with_label ("button");
  g_signal_connect (button, "clicked", G_CALLBACK (clicked), NULL);
  gtk_widget_set_halign (button, GTK_ALIGN_CENTER);
  gtk_widget_set_valign (button, GTK_ALIGN_CENTER);
  gtk_window_set_child (GTK_WINDOW (window), button);
  gtk_window_set_default_size (GTK_WINDOW (window), default_width, default_height);
  if (maximized)
    gtk_window_maximize (GTK_WINDOW (window));
  gtk_window_present (GTK_WINDOW (window));
  settle (600);
  hwnd = gdk_win32_surface_get_handle (gtk_native_get_surface (GTK_NATIVE (window)));
}

int
main (void)
{
  RECT before, now, half;
  POINT title, point;
  GtkWidget *maximize;
  double scale;
  LONG style;
  int width, height;

  context = g_main_context_default ();
  gtk_init ();
  CHECK (replace_is_window_arranged ());

  open_window (FALSE);
  scale = gdk_surface_get_scale (gtk_native_get_surface (GTK_NATIVE (window)));
  printf ("scale %g, work area %s\n", scale, text (work ()));
  style = GetWindowLong (hwnd, GWL_STYLE);
  CHECK ((style & (WS_CAPTION | WS_THICKFRAME | WS_MAXIMIZEBOX)) == (WS_CAPTION | WS_THICKFRAME | WS_MAXIMIZEBOX));
  CHECK (same (outer (), client ()), "%s", text (outer ()));

  /* Dragging it as it was opened: going fullscreen once made this work */
  before = outer ();
  drag_by (place_of (gtk_window_get_titlebar (GTK_WINDOW (window))), 60, 40);
  now = outer ();
  CHECK (abs ((int) (now.left - before.left) - 60) <= 16 * scale && abs ((int) (now.top - before.top) - 40) <= 16 * scale,
         "%s, was %s", text (now), text (before));
  CHECK (now.right - now.left == before.right - before.left && now.bottom - now.top == before.bottom - before.top);

  /* Maximizing and restoring, asked for by GTK and by Windows */
  before = outer ();
  gtk_window_maximize (GTK_WINDOW (window));
  settle (500);
  CHECK (gtk_window_is_maximized (GTK_WINDOW (window)) && same (client (), work ()), "%s", text (client ()));
  gtk_window_unmaximize (GTK_WINDOW (window));
  settle (500);
  CHECK (same (outer (), before), "%s, was %s", text (outer ()), text (before));
  PostMessage (hwnd, WM_SYSCOMMAND, SC_MAXIMIZE, 0);
  settle (500);
  CHECK (gtk_window_is_maximized (GTK_WINDOW (window)) && same (client (), work ()), "%s", text (client ()));
  gtk_window_present (GTK_WINDOW (window));
  settle (200);
  CHECK (same (client (), work ()), "after presenting it");
  PostMessage (hwnd, WM_SYSCOMMAND, SC_RESTORE, 0);
  settle (500);
  CHECK (same (outer (), before), "%s, was %s", text (outer ()), text (before));

  /* Fullscreen from maximized, and back */
  gtk_window_maximize (GTK_WINDOW (window));
  settle (300);
  gtk_window_fullscreen (GTK_WINDOW (window));
  settle (500);
  now = client ();
  CHECK (now.right - now.left == GetSystemMetrics (SM_CXSCREEN) && now.bottom - now.top == GetSystemMetrics (SM_CYSCREEN),
         "%s", text (now));
  gtk_window_unfullscreen (GTK_WINDOW (window));
  settle (500);
  CHECK (gtk_window_is_maximized (GTK_WINDOW (window)) && same (client (), work ()), "%s", text (client ()));
  gtk_window_unmaximize (GTK_WINDOW (window));
  settle (500);
  CHECK (same (outer (), before), "%s, was %s", text (outer ()), text (before));

  /* Presenting it brings it back from minimized, maximized as it was, and in
   * front of another window
   */
  gtk_window_maximize (GTK_WINDOW (window));
  settle (300);
  gtk_window_minimize (GTK_WINDOW (window));
  settle (300);
  {
    HWND other = CreateWindowW (L"STATIC", L"other", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 300, 300, NULL, NULL, NULL, NULL);
    SetForegroundWindow (other);
    settle (100);
    CHECK (IsIconic (hwnd) && GetForegroundWindow () == other);
    gtk_window_present (GTK_WINDOW (window));
    settle (400);
    CHECK (!IsIconic (hwnd) && gtk_window_is_maximized (GTK_WINDOW (window)) && GetForegroundWindow () == hwnd);
    DestroyWindow (other);
  }
  gtk_window_unmaximize (GTK_WINDOW (window));
  settle (500);
  CHECK (same (outer (), before), "%s, was %s", text (outer ()), text (before));

  /* Dragging by the title bar */
  title = place_of (gtk_window_get_titlebar (GTK_WINDOW (window)));
  drag_by (title, 120, 90);
  now = outer ();
  printf ("dragged by %ld,%ld; %d ticks of 10 ms, longest pause %.1f ms\n",
          now.left - before.left, now.top - before.top, ticks, longest_gap / 1000.0);
  CHECK (abs ((int) (now.left - before.left) - 120) <= 16 * scale && abs ((int) (now.top - before.top) - 90) <= 16 * scale);
  CHECK (now.right - now.left == before.right - before.left && now.bottom - now.top == before.bottom - before.top);
  CHECK (ticks > 25 && longest_gap < 80 * 1000, "the program runs on meanwhile");

  /* The button's release came through: the next click works */
  point = place_of (button);
  mouse (MOUSEEVENTF_MOVE, point);
  settle (100);
  mouse (MOUSEEVENTF_LEFTDOWN, point);
  settle (60);
  mouse (MOUSEEVENTF_LEFTUP, point);
  settle (200);
  CHECK (clicks == 1, "%d", clicks);

  /* Sizing by the edge, which lies in the shadow */
  before = outer ();
  point = place_of (window);
  {
    graphene_rect_t bounds;
    double x, y;
    g_assert (gtk_widget_compute_bounds (window, window, &bounds));
    gtk_native_get_surface_transform (GTK_NATIVE (window), &x, &y);
    point.x = before.left + (x + bounds.origin.x + bounds.size.width + 3) * scale;
  }
  drag_by (point, 90, 0);
  now = outer ();
  CHECK (now.left == before.left && abs ((int) (now.right - before.right) - 90) <= 4 * scale, "%s, was %s", text (now), text (before));

  /* A new title takes the window out of sight only for Windows' own drawing */
  {
    char named[32] = "";
    gtk_window_set_title (GTK_WINDOW (window), "Another");
    GetWindowTextA (hwnd, named, sizeof named);
    CHECK (strcmp (named, "Another") == 0, "%s", named);
    CHECK (IsWindowVisible (hwnd));
  }

  /* Windows knows where the maximize button is, and GTK gets the click */
  maximize = find_class (window, "maximize");
  point = place_of (maximize);
  CHECK (SendMessage (hwnd, WM_NCHITTEST, 0, MAKELPARAM (point.x, point.y)) == HTMAXBUTTON);
  title = place_of (gtk_window_get_titlebar (GTK_WINDOW (window)));
  CHECK (SendMessage (hwnd, WM_NCHITTEST, 0, MAKELPARAM (title.x, title.y)) == HTCLIENT);
  mouse (MOUSEEVENTF_MOVE, point);
  settle (100);
  CHECK (gtk_widget_get_state_flags (maximize) & GTK_STATE_FLAG_PRELIGHT);
  mouse (MOUSEEVENTF_LEFTDOWN, point);
  settle (60);
  mouse (MOUSEEVENTF_LEFTUP, point);
  settle (500);
  CHECK (gtk_window_is_maximized (GTK_WINDOW (window)));
  gtk_window_unmaximize (GTK_WINDOW (window));
  settle (400);

  /* Snapped to the left half, as Windows does it for a window with borders
   * (over by those at the sides and the bottom) and for one without
   */
  before = outer ();
  gtk_window_get_default_size (GTK_WINDOW (window), &width, &height);
  for (int borders = 1; borders >= 0; borders--)
    {
      int border = borders * (GetSystemMetrics (SM_CXSIZEFRAME) + GetSystemMetrics (SM_CXPADDEDBORDER));

      half = work ();
      half.right = (half.left + half.right) / 2;
      arranged = 1;
      SetWindowPos (hwnd, NULL, half.left - border, half.top, half.right - half.left + 2 * border,
                    half.bottom - half.top + border, SWP_NOZORDER | SWP_NOACTIVATE);
      settle (400);
      CHECK (same (client (), half), "border %d: %s", border, text (client ()));
      CHECK (gtk_widget_has_css_class (window, "tiled-top"));
      {
        double x, y;
        graphene_rect_t bounds;
        gtk_native_get_surface_transform (GTK_NATIVE (window), &x, &y);
        g_assert (gtk_widget_compute_bounds (window, window, &bounds));
        CHECK (x == 0 && y == 0 && (int) (bounds.size.width * scale + 0.5) >= half.right - half.left - 1, "no shadow");
      }
      gtk_window_present (GTK_WINDOW (window));
      settle (200);
      CHECK (same (client (), half), "after presenting it");
      if (border == 0)
        {
          gtk_window_fullscreen (GTK_WINDOW (window));
          settle (400);
          arranged = 0;
          gtk_window_unfullscreen (GTK_WINDOW (window));
          settle (400);
          CHECK (same (client (), half) && gtk_widget_has_css_class (window, "tiled-top"), "after fullscreen");
        }
      arranged = 0;
      SetWindowPos (hwnd, NULL, before.left, before.top, before.right - before.left, before.bottom - before.top,
                    SWP_NOZORDER | SWP_NOACTIVATE);
      settle (400);
      now = outer ();
      CHECK (same (now, before) && same (client (), before) && !gtk_widget_has_css_class (window, "tiled-top"),
             "%s, was %s", text (now), text (before));
      {
        int w, h;
        gtk_window_get_default_size (GTK_WINDOW (window), &w, &h);
        CHECK (w == width && h == height, "remembered %dx%d, was %dx%d", w, h, width, height);
      }
    }
  gtk_window_destroy (GTK_WINDOW (window));
  settle (200);

  /* Opened maximized, then restored: the size asked for */
  open_window (TRUE);
  CHECK (same (client (), work ()), "%s", text (client ()));
  gtk_window_unmaximize (GTK_WINDOW (window));
  settle (500);
  CHECK (gtk_widget_get_width (window) == default_width && gtk_widget_get_height (window) == default_height,
         "%dx%d", gtk_widget_get_width (window), gtk_widget_get_height (window));

  printf ("%d failed\n", failures);
  return failures != 0;
}
