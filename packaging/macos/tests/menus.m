/* A menu opened with a right click, as Kubecord's are, and a left click on one
 * of its items, over and over, without macOS telling that the pointer came in:
 * the clicks here are not real, and the pointer is elsewhere. Then clicks beside
 * the menu, which must close it and press nothing. */
#include <gtk/gtk.h>
#include <gdk/macos/gdkmacos.h>
#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#define N 6
#define ROUNDS 24
static NSUInteger down; static NSUInteger buttons (id self, SEL cmd) { return down; }
/* Made up, one says button 0 whichever it is. */
static NSInteger number (id self, SEL cmd) { NSEventType t = [(NSEvent *) self type]; return t == NSEventTypeRightMouseDown || t == NSEventTypeRightMouseUp ? 1 : 0; }
static GtkWidget *win, *menu, *item[N]; static int got = -1, landed, lost, wrong, beside, stayed, pressed_beside, never; static gpointer app_;
static void clicked (GtkButton *b, gpointer d) { got = GPOINTER_TO_INT (d); gtk_popover_popdown (GTK_POPOVER (menu)); }
static void closed (GtkPopover *p, gpointer d) { gtk_widget_unparent (GTK_WIDGET (p)); menu = NULL; }
static void asked (GtkGestureClick *g, int n, double x, double y, gpointer d) {
  gtk_gesture_set_state (GTK_GESTURE (g), GTK_EVENT_SEQUENCE_CLAIMED);
  menu = gtk_popover_new (); GtkWidget *box = gtk_box_new (GTK_ORIENTATION_VERTICAL, 2);
  for (int i = 0; i < N; i++) { item[i] = gtk_button_new_with_label ("An item of the menu"); g_signal_connect (item[i], "clicked", G_CALLBACK (clicked), GINT_TO_POINTER (i)); gtk_box_append (GTK_BOX (box), item[i]); }
  gtk_popover_set_child (GTK_POPOVER (menu), box); gtk_popover_set_has_arrow (GTK_POPOVER (menu), FALSE); gtk_widget_set_halign (menu, GTK_ALIGN_START);
  gtk_widget_set_parent (menu, win); gtk_popover_set_pointing_to (GTK_POPOVER (menu), &(GdkRectangle) { x, y, 1, 1 });
  g_signal_connect (menu, "closed", G_CALLBACK (closed), 0); gtk_popover_popup (GTK_POPOVER (menu)); }
/* at (x, y) of the widget's own window */
static void post (int type, GtkWidget *native, double x, double y) { NSWindow *w = gdk_macos_surface_get_native_window (GDK_MACOS_SURFACE (gtk_native_get_surface (GTK_NATIVE (native)))); double h = [[w contentView] frame].size.height;
  [NSApp postEvent:[NSEvent mouseEventWithType:type location:NSMakePoint (x, h - y) modifierFlags:0 timestamp:[[NSProcessInfo processInfo] systemUptime] windowNumber:[w windowNumber] context:nil eventNumber:0 clickCount:1 pressure:0] atStart:NO]; }
static void on_item (int type, int i) { graphene_point_t p; double dx, dy; if (!menu || !gtk_widget_compute_point (item[i], menu, &GRAPHENE_POINT_INIT (30, 10), &p)) return; gtk_native_get_surface_transform (GTK_NATIVE (menu), &dx, &dy); post (type, menu, p.x + dx, p.y + dy); }
static gboolean step (gpointer d) { static int at, n; int i = n % N; gboolean outside = n >= ROUNDS;
  switch (at) {
  case 0: got = -1; down = 2; post (NSEventTypeRightMouseDown, win, 60, 60); break;
  case 1: down = 0; post (NSEventTypeRightMouseUp, win, 60, 60); break;
  case 5: if (!menu || !gtk_widget_get_mapped (menu)) { never++; at = 9; break; } down = 1; if (outside) post (NSEventTypeLeftMouseDown, win, 420, 440); else on_item (NSEventTypeLeftMouseDown, i); break;
  case 6: down = 0; if (outside) post (NSEventTypeLeftMouseUp, win, 420, 440); else on_item (NSEventTypeLeftMouseUp, i); break;
  case 9: if (outside) { beside++; if (menu) stayed++; if (got >= 0) pressed_beside++; } else if (got == i) landed++; else if (got < 0) lost++; else wrong++; if (menu) gtk_popover_popdown (GTK_POPOVER (menu)); break;
  case 11: at = -1; if (++n == ROUNDS + 6) { g_print ("menu: %d clicks landed, %d lost, %d on another; beside it %d, stayed open %d, pressed something %d; never opened %d\n", landed, lost, wrong, beside, stayed, pressed_beside, never); g_application_quit (app_); return FALSE; } }
  at++; return TRUE; }
static gboolean go (gpointer d) { g_timeout_add (50, step, 0); return FALSE; }
static void act (GtkApplication *a) { app_ = a; win = gtk_application_window_new (a); gtk_window_set_default_size (GTK_WINDOW (win), 460, 480); GtkWidget *area = gtk_box_new (GTK_ORIENTATION_VERTICAL, 0); GtkGesture *g = gtk_gesture_click_new (); gtk_gesture_single_set_button (GTK_GESTURE_SINGLE (g), 3); g_signal_connect (g, "pressed", G_CALLBACK (asked), 0); gtk_widget_add_controller (area, GTK_EVENT_CONTROLLER (g)); gtk_window_set_child (GTK_WINDOW (win), area); gtk_window_present (GTK_WINDOW (win)); g_timeout_add (900, go, 0); }
int main (int c, char **v) { method_setImplementation (class_getClassMethod ([NSEvent class], @selector (pressedMouseButtons)), (IMP) buttons); method_setImplementation (class_getInstanceMethod ([NSEvent class], @selector (buttonNumber)), (IMP) number);
  [[NSUserDefaults standardUserDefaults] registerDefaults:@{@"ApplePersistenceIgnoreState": @YES}]; GtkApplication *a = gtk_application_new ("io.github.kyleraykbs.MenuTest", G_APPLICATION_NON_UNIQUE); g_signal_connect (a, "activate", G_CALLBACK (act), 0); return g_application_run (G_APPLICATION (a), c, v); }
