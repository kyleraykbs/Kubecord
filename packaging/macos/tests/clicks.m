/* Clicks down a list of buttons as Kubecord's server rail has them: a card
 * beside the one under the pointer goes on the press, a clicked button is made
 * anew. Counts clicks that were lost or went to another button. */
#include <gtk/gtk.h>
#include <gdk/macos/gdkmacos.h>
#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#define N 6
/* GTK asks macOS which buttons are down; the ones pressed here are not real. */
static NSUInteger down; static NSUInteger buttons (id self, SEL cmd) { return down; }
static GtkWidget *win, *box, *slot[N], *card; static int got = -1, clicks, presses, lost[5], wrong[5], tried[5]; static gpointer app_;
static void hide (void) { if (card) { GtkWidget *w = card; card = NULL; gtk_popover_popdown (GTK_POPOVER (w)); gtk_widget_unparent (w); } }
static gboolean hide_idle (gpointer d) { if (card == d) hide (); return FALSE; }
static void came (GtkEventController *c, double x, double y, gpointer d) { GtkWidget *b = gtk_event_controller_get_widget (c); hide (); card = gtk_popover_new (); gtk_widget_set_can_target (card, FALSE); gtk_widget_set_can_focus (card, FALSE); gtk_popover_set_autohide (GTK_POPOVER (card), FALSE); gtk_popover_set_position (GTK_POPOVER (card), GTK_POS_RIGHT); gtk_popover_set_child (GTK_POPOVER (card), gtk_label_new ("A Server")); gtk_widget_set_parent (card, b); gtk_popover_popup (GTK_POPOVER (card)); }
static void went (GtkEventController *c, gpointer d) { if (card) { gtk_popover_popdown (GTK_POPOVER (card)); g_idle_add_full (110, hide_idle, card, 0); } }
static void pressed (GtkGesture *g, int n, double x, double y, gpointer d) { presses++; hide (); }
static void make (int i);
static gboolean again (gpointer d) { make (GPOINTER_TO_INT (d)); return FALSE; }
static void unmapped (GtkWidget *b, gpointer d) { if (card && gtk_widget_get_parent (card) == b) hide (); }
static void clicked (GtkButton *b, gpointer d) { got = GPOINTER_TO_INT (d); clicks++; g_idle_add (again, d); }
static void make (int i) { GtkWidget *b = gtk_button_new_with_label ("S"); gtk_widget_set_size_request (b, 48, 48);
  GtkEventController *m = gtk_event_controller_motion_new (); g_signal_connect (m, "enter", G_CALLBACK (came), 0); g_signal_connect (m, "leave", G_CALLBACK (went), 0); gtk_widget_add_controller (b, m);
  GtkGesture *p = gtk_gesture_click_new (); gtk_gesture_single_set_button (GTK_GESTURE_SINGLE (p), 0); gtk_event_controller_set_propagation_phase (GTK_EVENT_CONTROLLER (p), GTK_PHASE_CAPTURE); g_signal_connect (p, "pressed", G_CALLBACK (pressed), 0); gtk_widget_add_controller (b, GTK_EVENT_CONTROLLER (p));
  gtk_widget_add_controller (b, GTK_EVENT_CONTROLLER (gtk_drag_source_new ()));
  g_signal_connect (b, "clicked", G_CALLBACK (clicked), GINT_TO_POINTER (i)); g_signal_connect (b, "unmap", G_CALLBACK (unmapped), 0);
  GtkWidget *old = slot[i]; if (old) { gtk_box_insert_child_after (GTK_BOX (box), b, old); gtk_box_remove (GTK_BOX (box), old); } else gtk_box_append (GTK_BOX (box), b); slot[i] = b; }
static void post (int type, int i, double dx) { NSWindow *w = gdk_macos_surface_get_native_window (GDK_MACOS_SURFACE (gtk_native_get_surface (GTK_NATIVE (win)))); double h = [[w contentView] frame].size.height; graphene_rect_t r; if (!gtk_widget_compute_bounds (slot[i], win, &r)) return;
  [NSApp postEvent:[NSEvent mouseEventWithType:type location:NSMakePoint (r.origin.x + 24 + dx, h - (r.origin.y + 24)) modifierFlags:0 timestamp:[[NSProcessInfo processInfo] systemUptime] windowNumber:[w windowNumber] context:nil eventNumber:0 clickCount:type == NSEventTypeMouseMoved ? 0 : 1 pressure:0] atStart:NO]; }
/* kinds: 0 waits for the card, 1 clicks at once on arriving, 2 again without moving, 3 moves a little while held, 4 the same but let go by the time GTK hears of it */
static gboolean step (gpointer d) { static int at, n, kind; int i = n % N;
  switch (at) {
  case 0: got = -1; down = 0; if (kind != 2) post (NSEventTypeMouseMoved, i, 0); if (kind == 1) { at++; post (NSEventTypeLeftMouseDown, i, 0); } break;
  case 1: post (NSEventTypeLeftMouseDown, i, 0); break;
  case 2: down = kind != 4; if (kind >= 3) post (NSEventTypeLeftMouseDragged, i, 3); break;
  case 3: post (NSEventTypeLeftMouseUp, i, kind >= 3 ? 3 : 0); break;
  case 4: down = 0; break;
  case 6: tried[kind]++; if (got < 0) lost[kind]++; else if (got != i) wrong[kind]++;
    at = -1; if (kind == 0) kind = 2; else if (kind == 2) { kind = 1; n++; } else if (kind == 1) { kind = 3; n++; } else if (kind == 3) { kind = 4; n++; } else { kind = 0; n++; }
    if (n == 40) { const char *k[] = { "after the card shows", "at once", "again, not moved", "moved while held", "moved, told late" }; for (int j = 0; j < 5; j++) g_print ("  %-22s %d clicks, %d lost, %d to another\n", k[j], tried[j], lost[j], wrong[j]); g_application_quit (app_); return FALSE; } }
  at++; return TRUE; }
static gboolean go (gpointer d) { g_timeout_add (50, step, 0); return FALSE; }
static void act (GtkApplication *a) { app_ = a; win = gtk_application_window_new (a); gtk_window_set_default_size (GTK_WINDOW (win), 400, 420); box = gtk_box_new (GTK_ORIENTATION_VERTICAL, 8); gtk_widget_set_halign (box, GTK_ALIGN_START); for (int i = 0; i < N; i++) make (i); gtk_window_set_child (GTK_WINDOW (win), box); gtk_window_present (GTK_WINDOW (win)); g_timeout_add (900, go, 0); }
int main (int c, char **v) { method_setImplementation (class_getClassMethod ([NSEvent class], @selector (pressedMouseButtons)), (IMP) buttons);
  [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskLeftMouseDown | NSEventMaskLeftMouseUp handler:^NSEvent *(NSEvent *e) { return e; }];
[[NSUserDefaults standardUserDefaults] registerDefaults:@{@"ApplePersistenceIgnoreState": @YES}]; GtkApplication *a = gtk_application_new ("io.github.kyleraykbs.ClickTest", G_APPLICATION_NON_UNIQUE); g_signal_connect (a, "activate", G_CALLBACK (act), 0); return g_application_run (G_APPLICATION (a), c, v); }
