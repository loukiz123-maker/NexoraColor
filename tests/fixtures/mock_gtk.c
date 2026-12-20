/* Scripted GTK double; pixel processing and PNG are real, GTK is not. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <unistd.h>
typedef struct Signal{char *name;void (*f)(void);void *data;unsigned long id;int blocked;struct Signal *next;} Signal;
typedef struct Obj{char *tag,*label,*path;double value;Signal *signals;struct Obj *next;} Obj;
static Obj *objects,*window,*firstscale;static unsigned long sid=1;static int scale_count;static int (*timer)(void *);static void *timer_data;
static Obj *obj(const char*t){Obj*o=calloc(1,sizeof(*o));o->tag=strdup(t);o->next=objects;objects=o;return o;}
static Signal *sig(Obj*o,const char*n){for(Signal*s=o->signals;s;s=s->next)if(!strcmp(s->name,n))return s;return NULL;}
static void emit0(Obj*o,const char*n){if(!o)return;Signal*s=sig(o,n);if(s&&!s->blocked)((void(*)(void*,void*))s->f)(o,s->data);}
static Obj *button(const char*n){for(Obj*o=objects;o;o=o->next)if(!strcmp(o->tag,"button")&&o->label&&!strcmp(o->label,n))return o;return NULL;}
static void logline(const char*s){const char*p=getenv("NC_TEST_LOG");if(!p)return;FILE*f=fopen(p,"a");if(f){fprintf(f,"%s\n",s);fclose(f);}}
void *gtk_application_new(const char*a,unsigned b){(void)a;(void)b;return obj("app");}
unsigned long g_signal_connect_data(Obj*o,const char*n,void(*f)(void),void*d,void*x,unsigned flags){(void)x;(void)flags;Signal*s=calloc(1,sizeof(*s));s->name=strdup(n);s->f=f;s->data=d;s->id=sid++;s->next=o->signals;o->signals=s;return s->id;}
void g_signal_handler_block(Obj*o,unsigned long id){for(Signal*s=o->signals;s;s=s->next)if(s->id==id)s->blocked=1;}
void g_signal_handler_unblock(Obj*o,unsigned long id){for(Signal*s=o->signals;s;s=s->next)if(s->id==id)s->blocked=0;}
void g_object_unref(void*p){(void)p;}
void *g_bytes_new(const void*p,size_t n){(void)n;Obj*o=obj("bytes");o->path=malloc(4);memcpy(o->path,p,4);return o;}
void g_bytes_unref(void*p){(void)p;}
unsigned g_timeout_add(unsigned a,int(*f)(void*),void*d){(void)a;timer=f;timer_data=d;return 1;}
int g_source_remove(unsigned n){(void)n;timer=NULL;return 1;}
char *g_file_get_path(Obj*o){return o->path?strdup(o->path):NULL;}
void g_free(void*p){free(p);}
void *gtk_application_window_new(void*a){(void)a;window=obj("window");return window;}
void gtk_window_set_title(void*a,const char*b){(void)a;(void)b;}
void gtk_window_set_icon_name(void*a,const char*b){(void)a;if(strstr(b,"NexoraColor"))logline("window-icon");}
void gtk_window_set_default_size(void*a,int b,int c){(void)a;(void)b;(void)c;}
void gtk_window_set_child(void*a,void*b){(void)a;(void)b;}
void gtk_window_present(void*a){(void)a;}
void *gtk_box_new(int a,int b){(void)a;(void)b;return obj("box");}
void gtk_box_append(void*a,void*b){(void)a;(void)b;}
#define VOID_INT(n) void n(void*a,int b){(void)a;(void)b;}
VOID_INT(gtk_widget_set_hexpand) VOID_INT(gtk_widget_set_vexpand) VOID_INT(gtk_widget_set_sensitive)
VOID_INT(gtk_widget_set_margin_top) VOID_INT(gtk_widget_set_margin_bottom) VOID_INT(gtk_widget_set_margin_start) VOID_INT(gtk_widget_set_margin_end)
VOID_INT(gtk_picture_set_can_shrink) VOID_INT(gtk_scale_set_draw_value)
void gtk_widget_set_size_request(void*a,int b,int c){(void)a;(void)b;(void)c;}
void *gtk_label_new(const char*s){Obj*o=obj("label");o->label=strdup(s);return o;}
void gtk_label_set_text(Obj*o,const char*s){free(o->label);o->label=strdup(s);logline(s);}
void gtk_label_set_xalign(void*a,float b){(void)a;(void)b;}
void gtk_label_set_ellipsize(void*a,int b){(void)a;(void)b;}
void *gtk_button_new_with_label(const char*s){Obj*o=obj("button");o->label=strdup(s);return o;}
void gtk_button_set_label(Obj*o,const char*s){free(o->label);o->label=strdup(s);}
void *gtk_picture_new(void){return obj("picture");}
void gtk_picture_set_paintable(void*a,Obj*b){(void)a;if(!b)return;unsigned char*p=(unsigned char*)b->path;char s[100];snprintf(s,sizeof(s),"pixel:%u,%u,%u,%u",p[0],p[1],p[2],p[3]);logline(s);}
void *gdk_memory_texture_new(int w,int h,int fmt,Obj*b,size_t stride){(void)w;(void)h;(void)fmt;(void)stride;Obj*o=obj("texture");o->path=b->path;return o;}
void *gtk_scale_new_with_range(int a,double b,double c,double d){(void)a;(void)b;(void)c;(void)d;Obj*o=obj("scale");if(!scale_count++)firstscale=o;return o;}
void gtk_range_set_value(Obj*o,double v){o->value=v;emit0(o,"value-changed");}
double gtk_range_get_value(Obj*o){return o->value;}
void *gtk_combo_box_text_new(void){return obj("combo");}
void gtk_combo_box_text_append_text(void*a,const char*b){(void)a;char text[512];snprintf(text,sizeof(text),"combo:%s",b);logline(text);}
void gtk_combo_box_text_remove_all(void*a){(void)a;}
void gtk_combo_box_set_active(Obj*o,int v){o->value=v;emit0(o,"changed");}
int gtk_combo_box_get_active(Obj*o){return (int)o->value;}
void *gtk_entry_new(void){return obj("entry");}
void gtk_entry_set_placeholder_text(void*a,const char*b){(void)a;(void)b;}
const char *gtk_editable_get_text(Obj*o){return o->label?o->label:"";}
void *gtk_file_chooser_native_new(const char*a,void*b,int action,const char*d,const char*e){(void)b;(void)d;(void)e;Obj*o=obj("dialog");o->value=action;o->label=strdup(a);return o;}
void gtk_file_chooser_set_current_name(void*a,const char*b){(void)a;(void)b;}
static const char *dialog_path(Obj*o){return getenv(o->value==1?"NC_TEST_OUTPUT":strstr(o->label,"LUT")?"NC_TEST_LUT":"NC_TEST_IMAGE");}
void *gtk_file_chooser_get_file(Obj*o){Obj*f=obj("file");f->path=(char*)dialog_path(o);return f;}
void gtk_native_dialog_show(Obj*o){Signal*s=sig(o,"response");if(s&&dialog_path(o))((void(*)(void*,int,void*))s->f)(o,-3,s->data);}
void gtk_native_dialog_destroy(void*a){(void)a;}
static void tick(int count){for(int i=0;i<count;i++){usleep(10000);if(timer)timer(timer_data);}}
int g_application_run(Obj*app,int argc,char**argv){
 if(argc>1){Obj*f=obj("file");f->path=argv[1];Obj*files[]={f};Signal*s=sig(app,"open");if(s)((void(*)(void*,void**,int,const char*,void*))s->f)(app,(void**)files,1,"",s->data);}else emit0(app,"activate");
 tick(30);emit0(button("Импорт LUT .cube"),"clicked");tick(30);
 for(Obj*o=objects;o;o=o->next)if(!strcmp(o->tag,"entry")){o->label=strdup("LoOk");logline("gtk:search");emit0(o,"changed");break;}
 emit0(button("☆ В избранное"),"clicked");
 if(firstscale)gtk_range_set_value(firstscale,10);tick(30);emit0(button("Сохранить как PNG"),"clicked");tick(30);
 if(window){Signal*s=sig(window,"close-request");if(s)((int(*)(void*,void*))s->f)(window,s->data);}return 0;
}
