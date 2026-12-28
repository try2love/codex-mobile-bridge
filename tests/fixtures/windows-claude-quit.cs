using System;
using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Threading;
class InlineItem : Button {
    public Action Open; public bool Expanded;
    public string ErrorMarker;
    public void Submit(){OnClick();}
    protected override AutomationPeer OnCreateAutomationPeer(){return new InlinePeer(this);}
}
class InlinePeer : ButtonAutomationPeer,IExpandCollapseProvider,IInvokeProvider {
    readonly InlineItem item;
    public InlinePeer(InlineItem owner):base(owner){item=owner;}
    protected override AutomationControlType GetAutomationControlTypeCore(){return AutomationControlType.MenuItem;}
    public override object GetPattern(PatternInterface pattern){return pattern==PatternInterface.ExpandCollapse||pattern==PatternInterface.Invoke?this:base.GetPattern(pattern);}
    public void Invoke(){
        if(item.ErrorMarker!=null) {
            item.Dispatcher.Invoke(new Action(item.Submit));
            File.AppendAllText(item.ErrorMarker,"provider-error\n");
            throw new InvalidOperationException("Exit accepted, provider acknowledgement lost");
        }
        item.Dispatcher.BeginInvoke(new Action(item.Submit));
    }
    public void Expand(){item.Dispatcher.Invoke(new Action(()=>{item.Expanded=true;if(item.Open!=null)item.Open();}));}
    public void Collapse(){item.Dispatcher.Invoke(new Action(()=>item.Expanded=false));}
    public ExpandCollapseState ExpandCollapseState {get{return item.Expanded?ExpandCollapseState.Expanded:ExpandCollapseState.Collapsed;}}
}
class QuitFixture {
    [STAThread] static void Main(string[] args) {
        Console.Error.WriteLine("fixture process started");
        var app=new Application(); var window=new Window {Title="Claude",Width=360,Height=240};
        window.SourceInitialized+=(sender,eventArgs)=>Console.Error.WriteLine("fixture window initialized");
        Action quit=null;
        if(args[3]=="native-popup") {
            var menu=new Menu();var file=new MenuItem {Header="File"};var exit=new MenuItem {Header="Exit"};
            file.Items.Add(exit);menu.Items.Add(file);window.Content=menu;
            exit.Click+=(sender,eventArgs)=>quit();
        } else {
            // Match the product's in-window accessible menu shape. Real UIA
            // provider methods expand/invoke directly, without key injection.
            var menu=new StackPanel();var file=new InlineItem {Content="File"};
            var exit=new InlineItem {Content="Exit",Visibility=args[3]=="normal"||args[3]=="pending"||args[3]=="dispatch-error"||args[3]=="expired"||args[3]=="changed"?Visibility.Visible:Visibility.Collapsed};
            if(args[3]=="dispatch-error")exit.ErrorMarker=args[2];
            file.Open=()=>{File.AppendAllText(args[2],"expanded\n");exit.Visibility=Visibility.Visible;};
            menu.Children.Add(file);menu.Children.Add(exit);window.Content=menu;
            exit.Click+=(sender,eventArgs)=>quit();
        }
        var timer=new DispatcherTimer {Interval=TimeSpan.FromMilliseconds(100)};
        var deadline=DateTime.UtcNow.AddSeconds(45);
        timer.Tick+=(sender,eventArgs)=>{if(File.Exists(args[1])||DateTime.UtcNow>=deadline)app.Shutdown();};
        quit=()=>{
            File.AppendAllText(args[2],"exit\n");
            if(args[3]=="dispatch-error") {
                // Keep the app alive beyond the helper's observation window,
                // like native asynchronous session saving after app.quit().
                var saving=new DispatcherTimer {Interval=TimeSpan.FromSeconds(6)};
                saving.Tick+=(s,e)=>{saving.Stop();app.Shutdown();};saving.Start();
            } else if(args[3]=="pending") {
                var confirm=new Window {Title="Save changes",Owner=window,Width=260,Height=120};
                var buttons=new StackPanel();var keep=new Button {Content="Wait for Claude"};
                keep.Click+=(s,e)=>{File.AppendAllText(args[2],"answered\n");confirm.Close();};
                buttons.Children.Add(keep);confirm.Content=buttons;confirm.ShowDialog();
            } else app.Shutdown();
        };
        window.Loaded+=(sender,eventArgs)=>{
            Console.Error.WriteLine("fixture window loaded");
            if(args[3]=="initialize"||args[3]=="hidden-quit")window.Hide();
            if(args[3]=="hidden-quit")window.IsVisibleChanged+=(s,e)=>{if(window.IsVisible)File.AppendAllText(args[2],"shown\n");};
            if(args[3]=="background-cleanup-foreign") {
                var other=new Window {Title="Developer Tools - file:///C:/Claude/main_window/index.html",Owner=window,Width=260,Height=120};
                other.Closing+=(s,e)=>File.AppendAllText(args[2],"foreign-closed\n");other.Show();
            }
            File.WriteAllText(args[0],Process.GetCurrentProcess().Id.ToString());
        };
        timer.Start();app.Run(window);
    }
}
